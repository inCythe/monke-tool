//! Shared state between the UI thread and the monitoring engine.

use crate::model::{fmt_duration, Account, AccountRuntime, Config, Level, LogEntry};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const MAX_LOGS: usize = 500;

/// A render lease is only eligible from a fresh, running monitor verdict. The
/// Android controller additionally restores the client currently opened large.
/// No process probing here: a control poll must not add root-shell work.
pub fn render_adapter_targets(s: &Shared) -> String {
    if !s.running { return String::new(); }
    s.accounts.iter().filter(|rt| {
        !rt.account.skip && rt.client_pid != 0 && rt.status != crate::model::Status::Idle
            && rt.last_check.is_some_and(|t| t.elapsed() <= std::time::Duration::from_secs(6))
    }).map(|rt| format!("{}\t1\t{}", rt.account.package_or_default(), u8::from(rt.status.is_online() && rt.detail == "in game")))
        .collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod render_adapter_tests {
    use super::*;
    #[test]
    fn only_fresh_running_processes_allow_reduction_during_startup() {
        let mut s = Shared::default(); s.running = true;
        let mut rt = AccountRuntime::new(Account { package: "astral.test".into(), ..Default::default() });
        rt.client_pid = 42; rt.status = crate::model::Status::Launching; rt.detail = "in game".into(); rt.last_check = Some(Instant::now());
        s.accounts.push(rt);
        assert_eq!(render_adapter_targets(&s), "astral.test\t1\t0");
        s.accounts[0].detail = "teleporting".into();
        assert_eq!(render_adapter_targets(&s), "astral.test\t1\t0");
        s.accounts[0].status = crate::model::Status::Online;
        s.accounts[0].detail = "in game".into();
        assert_eq!(render_adapter_targets(&s), "astral.test\t1\t1");
        s.accounts[0].client_pid = 0;
        assert_eq!(render_adapter_targets(&s), "");
        s.accounts[0].client_pid = 42;
        s.accounts[0].last_check = Some(Instant::now() - std::time::Duration::from_secs(7));
        assert_eq!(render_adapter_targets(&s), "");
        s.accounts[0].last_check = Some(Instant::now()); s.accounts[0].account.skip = true;
        assert_eq!(render_adapter_targets(&s), "");
        s.accounts[0].account.skip = false; s.running = false;
        assert_eq!(render_adapter_targets(&s), "");
    }
}

/// One sample of fleet health, kept for the dashboard graphs.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub online: usize,
    pub total: usize,
    pub restarts: u32,
}

/// One point of per-device history for the little charts.
#[derive(Clone, Copy, Debug, Default)]
pub struct TelSample {
    pub cpu: f32,
    pub mem: f32,
    pub rx: f32,
    pub tx: f32,
    pub at: Option<Instant>,
}

pub const MAX_TEL_SAMPLES: usize = 120;

/// Live numbers pulled from a phone's shell.
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub pad_code: String,
    pub name: String,
    pub mem_total_mb: u32,
    pub mem_used_mb: u32,
    pub swap_total_mb: u32,
    pub swap_used_mb: u32,
    pub disk_total_gb: f32,
    pub disk_used_gb: f32,
    pub load1: f32,
    pub load5: f32,
    pub load15: f32,
    pub cpu_pct: f32,
    pub rx_total: u64,
    pub tx_total: u64,
    pub rx_kbps: f32,
    pub tx_kbps: f32,
    pub temp_c: f32,
    pub clients: u32,
    pub error: String,
    pub checked_at: Option<Instant>,
    pub history: VecDeque<TelSample>,
}

impl Telemetry {
    pub fn mem_pct(&self) -> f32 {
        if self.mem_total_mb == 0 {
            0.0
        } else {
            self.mem_used_mb as f32 / self.mem_total_mb as f32
        }
    }

    pub fn swap_pct(&self) -> f32 {
        if self.swap_total_mb == 0 {
            0.0
        } else {
            self.swap_used_mb as f32 / self.swap_total_mb as f32
        }
    }

    pub fn disk_pct(&self) -> f32 {
        if self.disk_total_gb <= 0.0 {
            0.0
        } else {
            self.disk_used_gb / self.disk_total_gb
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeviceRow {
    pub pad_code: String,
    pub name: String,
    pub status: String,
    pub model: String,
    pub android: String,
}

pub struct Shared {
    pub running: bool,
    /// Latest saved config. The engine reads this each cycle so edits made in
    /// the UI take effect without restarting monitoring.
    pub config: Config,
    pub accounts: Vec<AccountRuntime>,
    pub logs: Vec<LogEntry>,
    pub devices: Vec<DeviceRow>,
    pub device_msg: String,
    /// Accounts found on the device by the auto-setup scan.
    pub detected: Vec<crate::device::DetectedApp>,
    pub detecting: bool,
    /// Rolling fleet history for the charts.
    pub history: VecDeque<Sample>,
    /// Per-device live telemetry.
    pub telemetry: Vec<Telemetry>,
    pub started: Instant,
    /// Incremented by the engine whenever it changes something worth repainting.
    pub revision: u64,
    /// Result of the root probe: `true` once a shell returned uid=0.
    pub root_ok: bool,
    /// Human-readable root status ("root via su", "no root (su: permission denied)").
    pub root_info: String,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            running: false,
            config: Config::default(),
            accounts: Vec::new(),
            logs: Vec::new(),
            devices: Vec::new(),
            device_msg: String::new(),
            detected: Vec::new(),
            detecting: false,
            history: VecDeque::new(),
            telemetry: Vec::new(),
            started: Instant::now(),
            revision: 0,
            root_ok: false,
            root_info: "checking…".into(),
        }
    }
}

pub type SharedRef = Arc<Mutex<Shared>>;

pub fn lock(shared: &SharedRef) -> std::sync::MutexGuard<'_, Shared> {
    // A poisoned lock only means a previous holder panicked; the data is still
    // structurally sound, so recover instead of propagating the panic.
    match shared.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// The UI context, so worker threads can wake the window when they change
/// something. Without this the dashboard only redraws when the user touches it:
/// egui sleeps between frames and has no idea the engine moved.
static UI_CTX: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub fn attach_ui(ctx: eframe::egui::Context) {
    if UI_CTX.set(ctx.clone()).is_err() {
        return;
    }
    // Android stops handing frames to a window that lost focus, and while no
    // frame runs nothing inside the UI can ask for one — a deadlock in practice:
    // the dashboard sat on stale numbers until the user touched it. Two pokes a
    // second from outside the render loop break that cycle; requests are cheap
    // and ignored while the surface is gone.
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        ctx.request_repaint();
    });
}

/// Ask for one more frame. Cheap and safe to call from any thread.
pub fn wake() {
    if let Some(ctx) = UI_CTX.get() {
        ctx.request_repaint();
    }
}

pub fn log(shared: &SharedRef, level: Level, msg: impl Into<String>) {
    let mut s = lock(shared);
    push_log(&mut s, level, msg);
}

fn push_log(s: &mut Shared, level: Level, msg: impl Into<String>) {
    let at = fmt_duration(s.started.elapsed().as_secs());
    let msg = msg.into();
    // Mirror to Android's log so engine behaviour is inspectable with
    // `logcat -s monke` (the in-app list is unreadable over a screenshot).
    #[cfg(target_os = "android")]
    {
        let line = format!("{at} {:?} {msg}", level);
        match level {
            Level::Error => log::error!("{line}"),
            Level::Warn => log::warn!("{line}"),
            _ => log::info!("{line}"),
        }
    }
    // The list ends with the process and at the next start; the file does not.
    crate::journal::line(level, &msg);
    s.logs.push(LogEntry { at, level, msg });
    if s.logs.len() > MAX_LOGS {
        let excess = s.logs.len() - MAX_LOGS;
        s.logs.drain(0..excess);
    }
    s.revision = s.revision.wrapping_add(1);
    wake();
}

pub fn set_status(
    shared: &SharedRef,
    index: usize,
    status: crate::model::Status,
    detail: impl Into<String>,
) {
    let mut s = lock(shared);
    if let Some(rt) = s.accounts.get_mut(index) {
        if rt.status != status {
            if status.is_online() {
                rt.online_since = Some(Instant::now());
            } else {
                rt.online_since = None;
            }
        }
        rt.status = status;
        rt.detail = detail.into();
        rt.last_check = Some(Instant::now());
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    wake();
}

/// Single label mapping used by the Android UI (JNI) and the runtime state
/// file consumed by the web dashboard, so both always show the same state.
pub fn account_label(status: crate::model::Status, detail: &str) -> &'static str {
    match detail.to_ascii_lowercase().as_str() {
        "in game" => "In game",
        "teleporting" => "Teleporting",
        "backgrounded" => "Backgrounded",
        "starting" => "Launching",
        "launching" | "queued" | "starting client" | "waiting to join" => "Launching",
        "restarting" | "manual rejoin" | "executor not loaded" => "Restarting",
        "disconnected" => "Disconnected",
        "banned (stopped)" => "Banned",
        "locked (stopped)" => "Locked",
        "login expired (stopped)" => "Login expired",
        "low memory" | "not responding" | "app closed"
        | "app restarted itself" | "stuck loading" => "Offline",
        "offline" | "teleport timed out" => "Offline",
        _ => status.label(),
    }
}

/// Accounts whose client was opened with the Open button: Roblox itself, no game.
static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn set_opened(user: &str, on: bool) {
    let key = user.to_ascii_lowercase();
    let mut opened = OPENED.lock().unwrap_or_else(|e| e.into_inner());
    opened.retain(|u| *u != key);
    if on {
        opened.push(key);
    }
}

pub fn is_opened(user: &str) -> bool {
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).contains(&user.to_ascii_lowercase())
}

/// `label`, or "Open" for a client that runs without anything waiting for it to
/// get into a game. With monitoring on that is an account set aside by hand;
/// with it off, one opened by hand whose log only shows Roblox's own screens.
pub fn shown_label<'a>(user: &str, label: &'a str, open: bool, monitoring: bool) -> &'a str {
    if !open {
        return label;
    }
    if monitoring {
        return if label == "Idle" { "Open" } else { label };
    }
    if label == "In game" {
        set_opened(user, false);
        return label;
    }
    if is_opened(user) && matches!(label, "Starting" | "Backgrounded" | "Disconnected" | "Offline") { "Open" } else { label }
}

/// Write the engine's resolved account states to disk (atomic rename) for the
/// web dashboard. Freshness is the epoch in the first field of each line.
pub fn write_runtime_state(shared: &SharedRef) {
    let s = lock(shared);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut out = String::new();
    for rt in &s.accounts {
        let detail = rt.detail.to_ascii_lowercase();
        let label = account_label(rt.status, &rt.detail);
        let online_like = matches!(
            detail.as_str(),
            "in game" | "teleporting" | "backgrounded" | "starting"
        );
        let exec = if s.config.exec_check && online_like {
            match rt.exec {
                Some(true) => "loaded",
                Some(false) => "missing",
                None => "",
            }
        } else {
            ""
        };
        out.push_str(&format!(
            "RT|{}|{}|{}|{}|{}|{}\n",
            now,
            rt.account.username,
            label,
            exec,
            rt.timer,
            rt.account.package_or_default()
        ));
    }
    let path = crate::model::Config::runtime_state_path();
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, out).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub fn clear_runtime_state() {
    let _ = std::fs::remove_file(crate::model::Config::runtime_state_path());
}

/// Keep the fleet history bounded (about 30 minutes at 5 s cadence).
pub const MAX_SAMPLES: usize = 360;

pub fn record_sample(s: &mut Shared) {
    let online = s
        .accounts
        .iter()
        .filter(|a| {
            a.detail.eq_ignore_ascii_case("in game")
                || a.detail.eq_ignore_ascii_case("teleporting")
        })
        .count();
    let total = s.accounts.len();
    let restarts: u32 = s.accounts.iter().map(|a| a.restarts).sum();
    if total == 0 {
        return;
    }
    s.history
        .push_back(Sample { online, total, restarts });
    while s.history.len() > MAX_SAMPLES {
        s.history.pop_front();
    }
}

pub fn totals(s: &Shared) -> (usize, usize, u32, usize) {
    let online = s.accounts.iter().filter(|a| a.status.is_online()).count();
    let total = s.accounts.len();
    let restarts: u32 = s.accounts.iter().map(|a| a.restarts).sum();
    let watching = s.accounts.iter().filter(|a| a.status != crate::model::Status::Idle).count();
    (online, total, restarts, watching)
}

fn account_key(account: &Account) -> String {
    let id = account.user_id.trim();
    if !id.is_empty() {
        return format!("id:{id}");
    }
    let name = account.username.trim();
    if !name.is_empty() {
        return format!("name:{}", name.to_lowercase());
    }
    format!(
        "new:{}:{}:{}",
        account.package.trim(),
        account.pad_code.trim(),
        account.server.trim()
    )
}

/// Runtime rows on the phone: they mirror the config while monitoring runs.
/// Without it nothing updates them, so there are none and the UI reads the
/// clients' real states instead.
pub fn mirror_accounts(s: &mut Shared, accounts: &[Account]) {
    if s.running {
        sync_accounts(s, accounts);
    } else if !s.accounts.is_empty() {
        s.accounts.clear();
        s.revision = s.revision.wrapping_add(1);
    }
}

/// Rebuild the runtime list from edited config while preserving status,
/// counters and uptime for accounts that still represent the same user.
pub fn sync_accounts(s: &mut Shared, accounts: &[Account]) {
    let old = std::mem::take(&mut s.accounts);
    let mut used = vec![false; old.len()];
    let mut next = Vec::with_capacity(accounts.len());

    for account in accounts {
        let key = account_key(account);
        let found = old
            .iter()
            .enumerate()
            .find(|(i, rt)| !used[*i] && account_key(&rt.account) == key)
            .map(|(i, _)| i);
        if let Some(i) = found {
            used[i] = true;
            let mut rt = old[i].clone();
            rt.account = account.clone();
            next.push(rt);
        } else {
            next.push(AccountRuntime::new(account.clone()));
        }
    }

    s.accounts = next;
    s.revision = s.revision.wrapping_add(1);
}

#[cfg(test)]
mod opened_tests {
    use super::*;

    #[test]
    fn rows_exist_only_while_monitoring() {
        let accounts = [Account { username: "A".into(), package: "free.nokaA".into(), ..Default::default() }];
        let mut s = Shared::default();
        mirror_accounts(&mut s, &accounts);
        assert!(s.accounts.is_empty());
        s.running = true;
        mirror_accounts(&mut s, &accounts);
        assert_eq!(s.accounts.len(), 1);
        s.running = false;
        mirror_accounts(&mut s, &accounts);
        assert!(s.accounts.is_empty());
    }

    #[test]
    fn a_client_opened_by_hand_shows_open_until_it_plays() {
        let show = |label, open, monitoring| shown_label("Opened_One", label, open, monitoring).to_string();
        // Not opened by hand: the log decides.
        assert_eq!(show("Disconnected", true, false), "Disconnected");
        set_opened("opened_one", true);
        assert_eq!(show("Starting", true, false), "Open");
        assert_eq!(show("Disconnected", true, false), "Open");
        assert_eq!(show("Offline", false, false), "Offline");
        assert_eq!(show("Locked", true, false), "Locked");
        // Joined a game by hand: from then on a drop is a drop.
        assert_eq!(show("In game", true, false), "In game");
        assert_eq!(show("Disconnected", true, false), "Disconnected");
        // Monitoring on: only an account it leaves alone.
        assert_eq!(show("Idle", true, true), "Open");
        assert_eq!(show("Idle", false, true), "Idle");
        assert_eq!(show("Launching", true, true), "Launching");
    }
}
