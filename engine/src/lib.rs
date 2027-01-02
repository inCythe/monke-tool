//! Monke Tool — Roblox auto-rejoin for cloud phones and local devices.
//!
//! A Rust/egui app. On the desktop it replaces the original Termux CLI and
//! drives cloud phones through the VSPhone CLI or `adb`. On Android it runs
//! on the device itself through a root shell (`su`/`vu`), the same model as
//! the Python tool.
//!
//! The crate builds two ways from one codebase:
//! - `src/main.rs`  -> desktop binary (`cargo build`)
//! - this lib       -> `cdylib` for Android (`cargo apk build`), entered via
//!   `android_main` below.

pub mod avatar;
pub mod clients;
pub mod proc_broker;
pub mod cookie_login;
pub mod cloner;
pub mod dash;
pub mod device;
pub mod engine;
pub mod icons;
pub mod journal;
pub mod robloxlogs;
pub mod screens;
#[cfg(target_os = "android")]
pub mod jni_bridge;
pub mod locks;
pub mod logscan;
#[cfg(test)]
mod logscan_sim;
pub mod model;
pub mod apis;
pub mod state;
pub mod theme;
pub mod ui;
pub mod update;
pub mod vault;

use eframe::egui;
use model::{Config, Level, Status};
use state::{lock, SharedRef};
use std::time::{Duration, Instant};

/// Android entry point used by cargo-apk / NativeActivity.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );
    device::wake_lock::init(&app);
    let options = eframe::NativeOptions {
        android_app: Some(app),
        ..viewport_options()
    };
    eframe::run_native("Monke Tool", options, Box::new(|cc| {
        theme::apply(&cc.egui_ctx);
        // Let worker threads wake the window when state changes.
        state::attach_ui(cc.egui_ctx.clone());
        Ok(Box::new(App::new()))
    }))
    .expect("eframe failed on Android");
}

fn viewport_options() -> eframe::NativeOptions {
    #[cfg_attr(target_os = "android", allow(unused_mut))]
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Monke Tool")
        // Stable id for eframe storage; keeps a stale maximized window
        // state from a previous build out of the way.
        .with_app_id("monke-tool");

    #[cfg(not(target_os = "android"))]
    {
        viewport = viewport
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([1024.0, 680.0])
            // Custom chrome: the native Windows title bar is replaced by the
            // in-app bar with minimise / maximise / close buttons.
            .with_decorations(false)
            .with_resizable(true);
    }

    eframe::NativeOptions {
        viewport,
        // Always open at the designed size; a remembered maximized state made
        // the dashboard look sparse on large monitors.
        persist_window: false,
        ..Default::default()
    }
}

/// Desktop entry point, shared shape with `android_main`.
pub fn run() -> eframe::Result {
    eframe::run_native(
        "Monke Tool",
        viewport_options(),
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            state::attach_ui(cc.egui_ctx.clone());
            Ok(Box::new(App::new()))
        }),
    )
}

struct App {
    cfg: Config,
    shared: SharedRef,
    engine: Option<engine::Engine>,
    page: ui::Page,
    save_pending: bool,
    maximized: bool,
    /// Last known window focus, to force a redraw when we come back.
    focused: bool,
    /// Frame counter + last report time, so "is the UI actually drawing?" can
    /// be answered from logcat without touching or focusing the window.
    frames: u64,
    last_frame_log: Instant,
}

impl App {
    fn new() -> Self {
        let cfg = Config::load();
        let shared: SharedRef = std::sync::Arc::new(std::sync::Mutex::new(state::Shared::default()));
        {
            let mut s = lock(&shared);
            s.config = cfg.clone();
            s.accounts = cfg
                .accounts
                .iter()
                .cloned()
                .map(model::AccountRuntime::new)
                .collect();
        }
        if cfg.device_mode.can_scan() {
            state::log(&shared, Level::Info, "probing device…");
        }
        // Root is the gate for everything on the device: scanning accounts,
        // launching clients and force-stopping them all go through it.
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let report = device::probe_root();
                let info = report.summary();
                {
                    let mut s = lock(&shared);
                    s.root_ok = report.ok();
                    s.root_info = info.clone();
                }
                if report.ok() {
                    state::log(&shared, Level::Ok, format!("root ready ({info})"));
                } else {
                    state::log(
                        &shared,
                        Level::Error,
                        format!("{info} — the app needs root to control Roblox"),
                    );
                }
            });
        }
        // Optional start page, handy for screenshots and demos:
        //   set MONKE_START_PAGE=accounts (or devices, settings, activity)
        let page = match std::env::var("MONKE_START_PAGE")
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "accounts" => ui::Page::Accounts,
            "devices" => ui::Page::Devices,
            "settings" => ui::Page::Settings,
            "activity" | "logs" => ui::Page::Logs,
            _ => ui::Page::Dashboard,
        };

        let app = Self {
            cfg,
            shared: shared.clone(),
            engine: None,
            page,
            save_pending: false,
            maximized: false,
            focused: true,
            frames: 0,
            last_frame_log: Instant::now(),
        };
        app.refresh_devices();
        app.prime_telemetry();
        app
    }

    fn start_monitoring(&mut self) {
        if self.cfg.accounts.is_empty() {
            state::log(&self.shared, Level::Warn, "add an account first");
            return;
        }
        // Without root nothing the engine does can work, so say so instead of
        // starting a loop that silently fails on every cycle.
        if !device::have_root() {
            let info = device::probe_root().summary();
            state::log(
                &self.shared,
                Level::Error,
                format!("{info} — root is required to start monitoring"),
            );
            return;
        }
        // A place id is what the deep link launches into; without one every
        // account is skipped and the engine only idles. Catch it here.
        if !self
            .cfg
            .accounts
            .iter()
            .any(|a| !self.cfg.effective_server(a).is_empty())
        {
            state::log(
                &self.shared,
                Level::Error,
                "no place id set — add one in Settings (Game → Place ID) before starting",
            );
            return;
        }
        {
            let mut s = lock(&self.shared);
            s.accounts = self
                .cfg
                .accounts
                .iter()
                .cloned()
                .map(model::AccountRuntime::new)
                .collect();
            s.logs.clear();
            s.started = Instant::now();
            s.running = true;
        }
        // Keep the CPU alive while monitoring, even with Roblox in front.
        device::wake_lock::hold(self.cfg.wake_lock);
        // And keep the process out of Doze so the engine is never frozen.
        device::ensure_unrestricted();
        self.engine = Some(engine::Engine::start(self.cfg.clone(), self.shared.clone(), false));
    }

    fn stop_monitoring(&mut self) {
        // Never join here: the worker may be inside a 150 s cloud round trip and
        // joining on the UI thread froze the window. Hand the join off instead.
        if let Some(e) = self.engine.take() {
            e.stop_async();
        }
        {
            let mut s = lock(&self.shared);
            s.running = false;
            for rt in s.accounts.iter_mut() {
                rt.status = Status::Idle;
                rt.online_since = None;
                rt.detail = "stopped".into();
            }
        }
        device::wake_lock::hold(false);
        state::log(&self.shared, Level::Info, "monitoring stopped");
    }

    /// One telemetry sample at startup so the dashboard is populated before Start.
    fn prime_telemetry(&self) {
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            // give the device list a moment to arrive first
            for _ in 0..40 {
                if !lock(&shared).devices.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            loop {
                let running = lock(&shared).running;
                if !running {
                    engine::collect_telemetry(&shared, &stop);
                }
                std::thread::sleep(Duration::from_secs(30));
            }
        });
    }

    fn refresh_devices(&self) {
        if !self.cfg.device_mode.can_scan() {
            return;
        }
        let cfg = self.cfg.clone();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let result = device::list_devices(&cfg);
            let mut s = lock(&shared);
            match result {
                Ok(rows) => {
                    s.device_msg = format!("{} device(s)", rows.len());
                    s.devices = rows;
                }
                Err(e) => {
                    s.device_msg = e;
                    s.devices.clear();
                }
            }
        });
    }

    /// Port of `auto_setup`: scan the phone for Roblox clients, read the account
    /// each one is signed into, then resolve a missing username/id via the API.
    fn detect_accounts(&self) {
        if !self.cfg.device_mode.can_scan() {
            state::log(
                &self.shared,
                Level::Warn,
                "auto setup needs the VSPhone or local-shell transport",
            );
            return;
        }
        {
            let mut s = lock(&self.shared);
            s.detecting = true;
            s.detected.clear();
        }
        state::log(
            &self.shared,
            Level::Info,
            "scanning clients for signed-in accounts…",
        );

        let cfg = self.cfg.clone();
        let shared = self.shared.clone();

        // Scan every phone in the account, not just the default one — accounts
        // live on whichever device they were signed into.
        let pads: Vec<String> = {
            let s = lock(&self.shared);
            let mut v: Vec<String> = s.devices.iter().map(|d| d.pad_code.clone()).collect();
            if v.is_empty() {
                v.push(cfg.effective_pad(&model::Account::default()));
            }
            v
        };

        std::thread::spawn(move || {
            let agent = apis::agent();
            let mut rows: Vec<device::DetectedApp> = Vec::new();
            let mut errors: Vec<String> = Vec::new();

            for pad in &pads {
                match device::detect_accounts(&cfg, pad) {
                    Ok(found) => rows.extend(found),
                    Err(e) => errors.push(format!("{pad}: {e}")),
                }
            }

            if rows.is_empty() && !errors.is_empty() {
                lock(&shared).detecting = false;
                state::log(&shared, Level::Error, format!("scan failed: {}", errors.join("; ")));
                return;
            }

            // Same completeness rule as User.update_user_info().
            for d in rows.iter_mut() {
                let has_id = d.signed_in();
                if has_id && d.username.trim().is_empty() {
                    if let Ok(name) = apis::username_from_id(&agent, &d.user_id) {
                        d.username = name;
                    }
                } else if !has_id && !d.username.trim().is_empty() {
                    if let Ok(id) = apis::id_from_username(&agent, &d.username) {
                        d.user_id = id;
                    }
                }
            }

            let total = rows.len();
            let signed = rows.iter().filter(|d| d.signed_in()).count();
            {
                let mut s = lock(&shared);
                s.detected = rows;
                s.detecting = false;
            }
            state::log(
                &shared,
                if signed > 0 { Level::Ok } else { Level::Warn },
                format!("scan found {total} client(s), {signed} signed in"),
            );
        });
    }

    /// Replace the account list with what the scan found (auto setup semantics).
    fn apply_detected(&mut self) {
        let detected = {
            let s = lock(&self.shared);
            s.detected.clone()
        };
        let accounts: Vec<model::Account> = detected
            .into_iter()
            .filter(|d| d.signed_in())
            .map(|d| model::Account {
                username: d.username,
                user_id: d.user_id,
                package: d.package,
                server: String::new(),
                // keep the phone the account was found on
                pad_code: d.pad_code,
                skip: false,
            })
            .collect();

        if accounts.is_empty() {
            state::log(&self.shared, Level::Warn, "nothing to apply — no signed-in clients");
            return;
        }

        let count = accounts.len();
        self.cfg.accounts = accounts;
        self.save_pending = true;
        {
            let mut s = lock(&self.shared);
            s.accounts = self
                .cfg
                .accounts
                .iter()
                .cloned()
                .map(model::AccountRuntime::new)
                .collect();
            s.detected.clear();
        }
        state::log(
            &self.shared,
            Level::Ok,
            format!("applied {count} account(s) from device scan"),
        );
    }

    fn rejoin_now(&self, idx: usize) {
        let cfg = self.cfg.clone();
        let shared = self.shared.clone();
        std::thread::spawn(move || engine::rejoin_now(cfg, shared, idx));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Frame heartbeat: proves whether the window is rendering at all.
        self.frames += 1;
        if self.last_frame_log.elapsed() >= Duration::from_secs(60) {
            #[cfg(target_os = "android")]
            log::info!(
                "ui frames={} focused={} dt={}ms",
                self.frames,
                self.focused,
                self.last_frame_log.elapsed().as_millis()
            );
            self.last_frame_log = Instant::now();
        }
        self.focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
        // Android draws under the system status bar; reserve space for it.
        #[cfg(target_os = "android")]
        egui::Panel::top("status_bar_space").show(ui, |ui| {
            ui.set_height(32.0);
        });

        // Root ui spans the whole window: capture it before panels carve it up.
        // (Unused on Android, where edge_resize is compiled out.)
        #[cfg_attr(target_os = "android", allow(unused_variables))]
        let window_rect = ui.max_rect();
        let (online, total, _restarts, _watching, running) = {
            let s = lock(&self.shared);
            let (o, t, r, w) = state::totals(&s);
            (o, t, r, w, s.running)
        };

        // Header ---------------------------------------------------------
        egui::Panel::top("top")
            .exact_size(theme::TITLEBAR_H)
            .show_separator_line(false)
            .frame(
                egui::Frame::NONE
                    .fill(theme::GROUND)
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| {
                let act = ui::titlebar(
                    ui,
                    &mut self.page,
                    running,
                    online,
                    total,
                    self.maximized,
                );
                let ctx = ui.ctx();
                if act.minimize {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                if act.maximize {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!self.maximized));
                }
                if act.close {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });

        // Page -------------------------------------------------------------
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE.fill(theme::GROUND).inner_margin(
                    // Equal padding on all sides keeps the page grid aligned
                    // with the sidebar and the title bar.
                    egui::Margin::symmetric(theme::S5 as i8, theme::S4 as i8),
                ),
            )
            .show(ui, |ui| {
                // Android hides the Devices page; never leave the UI stranded there.
                if !ui::page_visible(self.page) {
                    self.page = ui::Page::Dashboard;
                }
                // Without root the whole engine is inert — say so plainly.
                if ui::root_warning(ui, &self.shared) {
                    let shared = self.shared.clone();
                    std::thread::spawn(move || {
                        let r = device::reprobe_root();
                        let mut s = lock(&shared);
                        s.root_ok = r.ok();
                        s.root_info = r.summary();
                    });
                }
                ui.add_space(theme::S4);

                // Slide-only entrance: multiplying painter opacity across scroll
                // clips caused ghosting, so only the offset animates.
                let enter = ui::page_enter(ui.ctx(), self.page);
                if enter < 0.999 {
                    ui.add_space((1.0 - enter) * 8.0);
                }
                match self.page {
                ui::Page::Dashboard => {
                    let cfg = self.cfg.clone();
                    let shared = self.shared.clone();
                    let mut queued: Option<usize> = None;
                    let mut toggle = false;
                    egui::ScrollArea::vertical()
                        .animated(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui::dashboard(
                                ui,
                                &cfg,
                                &shared,
                                running,
                                &mut || toggle = true,
                                &mut |idx| queued = Some(idx),
                            );
                        });
                    if toggle {
                        if running {
                            self.stop_monitoring();
                        } else {
                            self.start_monitoring();
                        }
                    }
                    if let Some(idx) = queued {
                        self.rejoin_now(idx);
                    }
                }
                ui::Page::Accounts => {
                    let shared = self.shared.clone();
                    let out = egui::ScrollArea::vertical()
                        .animated(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| ui::accounts_page(ui, &mut self.cfg, &shared))
                        .inner;
                    if out.dirty {
                        self.save_pending = true;
                    }
                    if out.detect {
                        self.detect_accounts();
                    }
                    if out.apply {
                        self.apply_detected();
                    }
                }
                ui::Page::Devices => {
                    let shared = self.shared.clone();
                    let (dirty, refresh) = egui::ScrollArea::vertical()
                        .animated(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| ui::devices_page(ui, &mut self.cfg, &shared))
                        .inner;
                    if dirty {
                        self.save_pending = true;
                    }
                    if refresh {
                        self.refresh_devices();
                    }
                }
                ui::Page::Settings => {
                    if egui::ScrollArea::vertical()
                        .animated(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| ui::settings_page(ui, &mut self.cfg))
                        .inner
                    {
                        self.save_pending = true;
                    }
                }
                ui::Page::Logs => ui::logs_page(ui, &self.shared),
                }
            });

        // Track the real window state so the button shows the right glyph.
        self.maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));

        // Decorations are off on desktop, so edge hit-zones provide resizing.
        #[cfg(not(target_os = "android"))]
        edge_resize(ui.ctx(), window_rect);

        if self.save_pending {
            if let Err(e) = self.cfg.save() {
                state::log(&self.shared, Level::Error, format!("config save failed: {e}"));
            }
            {
                let mut s = lock(&self.shared);
                s.config = self.cfg.clone();
                state::sync_accounts(&mut s, &self.cfg.accounts);
            }
            self.save_pending = false;
        }

        // On Android, `request_repaint_after` only moves a deadline: the
        // looper stays asleep until an input event arrives, so the window
        // looked frozen until the user touched it. An immediate
        // `request_repaint()` pokes the event loop, which is what actually
        // keeps the numbers live. Keep it cheap: immediate only while a
        // monitor/telemetry is moving, deadline-based otherwise.
        // Desktop deadlines wake winit correctly. Do not redraw at the display
        // refresh rate just because monitoring is on; state changes also wake
        // the UI through state::wake().
        if cfg!(target_os = "android") && running {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Signal only: joining here could block shutdown for the full cloud
        // command timeout. Dropping the handle detaches the worker.
        if let Some(e) = self.engine.take() {
            e.signal_stop();
        }
        let _ = self.cfg.save();
    }
}

/// Custom resize borders, because the native decorations are disabled.
#[cfg(not(target_os = "android"))]
fn edge_resize(ctx: &egui::Context, rect: egui::Rect) {
    use egui::{CursorIcon, ResizeDirection as D, ViewportCommand};

    let (hover, pressed, maximized) = ctx.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.any_pressed(),
            i.viewport().maximized.unwrap_or(false),
        )
    });
    if maximized {
        return;
    }
    let Some(p) = hover else { return };

    let m = 5.0;
    let l = (p.x - rect.left()).abs() < m;
    let r = (rect.right() - p.x).abs() < m;
    let t = (p.y - rect.top()).abs() < m;
    let b = (rect.bottom() - p.y).abs() < m;
    if !(l || r || t || b) {
        return;
    }

    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeNwSe)),
        (true, _, _, _) => Some((D::West, CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((D::East, CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((D::South, CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((d, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }
}
