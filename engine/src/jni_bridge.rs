//! JNI surface for the Kotlin app (`com.monke.tool.Native`).
//!
//! Kotlin owns everything that needs a Looper — foreground service, ongoing
//! notification, floating overlay — while this side owns the rejoin engine:
//! root shell probing, client detection and the launch/rejoin loop.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use jni::objects::JClass;
use jni::sys::{jint, jstring};
use jni::JNIEnv;

use crate::engine::Engine;
use crate::model::Config;
use crate::state::{Shared, SharedRef};

struct Runtime {
    shared: SharedRef,
    engine: Option<Engine>,
}

static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();

fn runtime() -> MutexGuard<'static, Runtime> {
    RUNTIME
        .get_or_init(|| {
            let shared: SharedRef = Arc::new(Mutex::new(Shared::default()));
            Mutex::new(Runtime {
                shared,
                engine: None,
            })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}


/// Keep the saved accounts in step with the clients on this phone.
///
/// Runs on a short throttle whenever the UI or engine asks for state:
/// - the config has no accounts yet -> fill it from what the phone has
/// - a package changed account (username / user_id) -> update that account
/// - a new client package appeared -> add it
/// - the default place is empty -> adopt the place a client is in
/// How often the Android engine rescans appStorage and reloads the config
/// while monitoring. Kept in step with the poll interval so a manual logout or
/// a fresh sign-in is picked up within one loop instead of after a delay.
const SYNC_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

pub(crate) fn sync_accounts(shared: &SharedRef) {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    static MISSING: Mutex<Option<std::collections::HashMap<String, u32>>> = Mutex::new(None);

    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = *last {
            if t.elapsed() < SYNC_EVERY {
                return;
            }
        }
        *last = Some(Instant::now());
    }

    let mut cfg = Config::load();
    let pad = if cfg.pad_code.trim().is_empty() {
        "local".to_string()
    } else {
        cfg.pad_code.trim().to_string()
    };
    let mut changed = false;

    // A successful scan may legitimately be empty (no clients), but transient
    // shell failures are now retried inside detect_accounts. Only add valid
    // entries; never remove accounts just because a scan missed them.
    let detected = crate::device::detect_accounts(&cfg, &pad).ok();
    if let Some(found) = &detected {
        for d in found {
            match cfg.accounts.iter_mut().find(|a| a.package == d.package) {
                Some(existing) => {
                    if existing.username != d.username || existing.user_id != d.user_id {
                        existing.username = d.username.clone();
                        existing.user_id = d.user_id.clone();
                        changed = true;
                    }
                }
                None => {
                    cfg.accounts.push(crate::model::Account {
                        username: d.username.clone(),
                        user_id: d.user_id.clone(),
                        package: d.package.clone(),
                        server: String::new(),
                        pad_code: pad.clone(),
                    });
                    changed = true;
                }
            }
        }
    }

    // Auto-remove an uninstalled client only after it has been confirmed
    // missing several times in a row, and never while the engine is running.
    // This prevents a single transient root-shell/package-check result from
    // wiping the account list.
    if !cfg.accounts.is_empty() {
        let running = { crate::state::lock(shared).running };
        let pkgs: Vec<String> = {
            let mut v: Vec<String> = cfg
                .accounts
                .iter()
                .map(|a| a.package_or_default().trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
            v.sort();
            v.dedup();
            v
        };
        if !pkgs.is_empty() {
            if running {
                let mut m = MISSING.lock().unwrap_or_else(|e| e.into_inner());
                *m = None;
            } else {
                let mut script = String::new();
                for p in &pkgs {
                    script.push_str(&format!(
                        "if [ -d /data/data/{p} ] || [ -d /data/user/0/{p} ]; then echo \"PKG {p} yes\"; else echo \"PKG {p} no\"; fi; "
                    ));
                }
                if let Ok(out) = crate::device::run_script(&cfg, &pad, &script) {
                    let mut seen_any = false;
                    let mut gone_now: Vec<String> = Vec::new();
                    let mut present_now: Vec<String> = Vec::new();
                    for line in out.lines() {
                        if let Some(rest) = line.trim().strip_prefix("PKG ") {
                            if let Some(pkg) = rest.strip_suffix(" yes") {
                                seen_any = true;
                                present_now.push(pkg.trim().to_string());
                            } else if let Some(pkg) = rest.strip_suffix(" no") {
                                seen_any = true;
                                gone_now.push(pkg.trim().to_string());
                            }
                        }
                    }
                    if seen_any {
                        let mut m = MISSING.lock().unwrap_or_else(|e| e.into_inner());
                        let map = m.get_or_insert_with(std::collections::HashMap::new);
                        // Detected accounts are proof the package/data exists.
                        if let Some(found) = &detected {
                            for d in found {
                                present_now.push(d.package.clone());
                            }
                        }
                        for p in &present_now {
                            map.remove(p);
                        }
                        let mut gone: Vec<String> = Vec::new();
                        for p in &gone_now {
                            let streak = map.entry(p.clone()).or_insert(0);
                            *streak += 1;
                            if *streak >= 5 {
                                gone.push(p.clone());
                            }
                        }
                        if !gone.is_empty() {
                            let before = cfg.accounts.len();
                            cfg.accounts.retain(|a| {
                                !gone.contains(&a.package_or_default().trim().to_string())
                            });
                            if cfg.accounts.len() != before {
                                changed = true;
                                for p in &gone {
                                    map.remove(p);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if cfg.default_server.trim().is_empty() && !cfg.accounts.is_empty() {
        let pkgs: Vec<String> = cfg.accounts.iter().map(|a| a.package.clone()).collect();
        if let Ok(probes) = crate::device::client_probes(&cfg, &pad, &pkgs) {
            let mut names: Vec<&String> = probes.keys().collect();
            names.sort();
            if let Some(p) = names
                .iter()
                .filter_map(|n| probes.get(*n))
                .find(|p| !p.place_id.is_empty() && p.place_id != "0")
            {
                cfg.default_server = p.place_id.clone();
                changed = true;
            }
        }
    }
    if cfg.pad_code.trim().is_empty() {
        cfg.pad_code = pad;
        changed = true;
    }

    if changed {
        match cfg.save() {
            Ok(()) => log::info!(
                "accounts synced: {} account(s), place {}",
                cfg.accounts.len(),
                cfg.default_server
            ),
            Err(e) => log::warn!("account sync save failed: {e}"),
        }
    }

    let mut guard = crate::state::lock(shared);
    // While running, the engine's runtime rows must always mirror the config
    // (including when the list was empty after an earlier removal). When
    // stopped, keep runtime empty so the UI reads live client states instead.
    let accounts = cfg.accounts.clone();
    if guard.running || !guard.accounts.is_empty() {
        crate::state::sync_accounts(&mut guard, &accounts);
    }
    guard.config = cfg;
}

fn jstring_out(env: &mut JNIEnv, value: &str) -> jstring {
    match env.new_string(value) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn init_logging() {
    #[cfg(target_os = "android")]
    {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            android_logger::init_once(
                android_logger::Config::default().with_max_level(log::LevelFilter::Info),
            );
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_version<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    jstring_out(&mut env, concat!("monke-core ", env!("CARGO_PKG_VERSION")))
}

/// Returns "" when the engine started, otherwise the reason it refused.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_startEngine<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let mut rt = runtime();
    sync_accounts(&rt.shared);

    if rt.engine.is_some() {
        return jstring_out(&mut env, "");
    }

    let cfg = Config::load();
    {
        let mut s = crate::state::lock(&rt.shared);
        s.config = cfg.clone();
        // The engine's launch queue is built from the *runtime* accounts, not
        // the config; without this it starts and then does nothing.
        s.accounts = cfg
            .accounts
            .iter()
            .cloned()
            .map(crate::model::AccountRuntime::new)
            .collect();
        s.logs.clear();
        s.running = true;
        s.started = std::time::Instant::now();
    }

    if !crate::device::have_root() {
        crate::device::reprobe_root();
    }
    if !crate::device::have_root() {
        crate::state::lock(&rt.shared).running = false;
        let info = crate::device::probe_root().summary();
        return jstring_out(&mut env, &format!("root required: {info}"));
    }

    if cfg.accounts.is_empty() {
        crate::state::lock(&rt.shared).running = false;
        return jstring_out(&mut env, "no accounts configured");
    }

    let shared = rt.shared.clone();
    rt.engine = Some(Engine::start(cfg, shared));
    log::info!("engine started from kotlin");
    jstring_out(&mut env, "")
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_stopEngine<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let mut rt = runtime();
    if let Some(engine) = rt.engine.take() {
        engine.signal_stop();
        engine.stop_async();
    }
    // Stopping monitoring closes every Roblox client, exactly the way the
    // periodic kill-all does it: bring this app to the front, then pkill every
    // configured package.
    let cfg = {
        let s = crate::state::lock(&rt.shared);
        if s.config.accounts.is_empty() {
            Config::load()
        } else {
            s.config.clone()
        }
    };
    let pkgs: Vec<String> = cfg
        .accounts
        .iter()
        .map(|a| a.package_or_default().trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if !pkgs.is_empty() {
        // Stop is pressed from inside this app, so it is already foregrounded:
        // no need to bring it forward again. Just kill every client (two passes
        // to catch one that was mid-launch).
        let fg = crate::device::monke_foreground_script();
        let kill = crate::device::kill_all_script(&pkgs);
        let script = format!("{fg}; {kill}");
        let res = crate::device::run_script(&cfg, &cfg.pad_code, &script);
        match res {
            Ok(_) => crate::state::log(
                &rt.shared,
                crate::model::Level::Action,
                format!("monitoring stopped: closed {} client(s)", pkgs.len()),
            ),
            Err(e) => crate::state::log(
                &rt.shared,
                crate::model::Level::Error,
                format!("monitoring stopped: kill failed: {e}"),
            ),
        }
    }
    {
        // Drop the engine's runtime rows: with the engine stopped the UI asks
        // the logs for each client's state instead of showing stale statuses.
        let mut s = crate::state::lock(&rt.shared);
        s.running = false;
        s.accounts.clear();
    }
    crate::state::clear_runtime_state();
    jstring_out(&mut env, "")
}

/// Shared display setup: sort the requested resolution into a portrait base
/// (smaller x larger), lock ROTATION_90 so the logical display is landscape
/// (base 720x1080 + rotation 90 -> cur 1080x720), and set the density from the
/// smallest width in dp (density = min(w,h) * 160 / sw).
fn apply_display_now(width: i32, height: i32, smallest_width_dp: i32) -> Result<String, String> {
    if width <= 0 || height <= 0 {
        return Err("resolution not set".to_string());
    }
    let (base_w, base_h) = if width <= height {
        (width, height)
    } else {
        (height, width)
    };
    let mut parts: Vec<String> = vec![
        format!("wm size {base_w}x{base_h}"),
        "settings put system accelerometer_rotation 0".to_string(),
        "settings put system user_rotation 1".to_string(),
        "wm set-fix-to-user-rotation enabled".to_string(),
        "wm set-user-rotation lock 1".to_string(),
    ];
    let mut note = String::new();
    if smallest_width_dp > 0 {
        let min_side = base_w;
        let d = ((min_side as f64) * 160.0 / (smallest_width_dp as f64)).round() as i32;
        parts.push(format!("wm density {d}"));
        note = format!(" (sw {}dp)", smallest_width_dp);
    }
    let script = parts.join("; ");
    crate::device::run_on_this_device(&script)?;
    Ok(format!("{script}{note}"))
}

/// True when the phone already has the saved override resolution, density and
/// locked landscape rotation, so a background re-check does not re-run `wm`
/// every tick (which would cause needless config-change churn).
fn display_matches(width: i32, height: i32, smallest_width_dp: i32) -> bool {
    if width <= 0 || height <= 0 {
        return true;
    }
    let (base_w, base_h) = if width <= height {
        (width, height)
    } else {
        (height, width)
    };
    let want_density = if smallest_width_dp > 0 {
        Some(((base_w as f64) * 160.0 / (smallest_width_dp as f64)).round() as i32)
    } else {
        None
    };
    let script = "echo SZ; wm size; echo DN; wm density; echo ROT; settings get system user_rotation; settings get system accelerometer_rotation";
    let Ok(out) = crate::device::run_on_this_device(script) else {
        return false;
    };
    let mut section = "";
    let mut size_ok = false;
    let mut density_ok = want_density.is_none();
    let mut rotation = String::new();
    let mut accel = String::new();
    let want_size = format!("Override size: {base_w}x{base_h}");
    for line in out.lines() {
        let l = line.trim();
        match l {
            "SZ" => {
                section = "SZ";
                continue;
            }
            "DN" => {
                section = "DN";
                continue;
            }
            "ROT" => {
                section = "ROT";
                continue;
            }
            _ => {}
        }
        if section == "SZ" && l == want_size {
            size_ok = true;
        } else if section == "DN" {
            if let Some(d) = want_density {
                if l == format!("Override density: {d}") {
                    density_ok = true;
                }
            }
        } else if section == "ROT" {
            if rotation.is_empty() {
                rotation = l.to_string();
            } else if accel.is_empty() {
                accel = l.to_string();
            }
        }
    }
    size_ok && density_ok && rotation == "1" && accel == "0"
}

/// Apply a display override from the settings screen.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_applyDisplay<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    width: jint,
    height: jint,
    smallest_width_dp: jint,
) -> jstring {
    init_logging();
    // Persist the chosen display override in the config so it can be
    // reapplied after the app is closed/restarted or the phone reboots.
    if width > 0 && height > 0 {
        let mut cfg = Config::load();
        cfg.screen_width = width.max(0) as u32;
        cfg.screen_height = height.max(0) as u32;
        cfg.screen_dpi = smallest_width_dp.max(0) as u32;
        if let Err(e) = cfg.save() {
            return jstring_out(&mut env, &format!("save failed: {e}"));
        }
        let rt = runtime();
        crate::state::lock(&rt.shared).config = cfg;
    }
    match apply_display_now(width, height, smallest_width_dp) {
        Ok(desc) => {
            let _ = crate::device::start_display_keeper(width, height, smallest_width_dp);
            let rt = runtime();
            crate::state::log(
                &rt.shared,
                crate::model::Level::Action,
                format!("display set: {desc}"),
            );
            jstring_out(&mut env, "")
        }
        Err(e) => jstring_out(&mut env, &e),
    }
}

/// Called when the app opens: apply the saved resolution + landscape rotation
/// automatically (defaults 720x1080, sw 540dp -> 213 dpi). Silent if unset.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_autoDisplay<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let cfg = Config::load();
    if cfg.screen_width > 0 && cfg.screen_height > 0 {
        let w = cfg.screen_width as i32;
        let h = cfg.screen_height as i32;
        let d = cfg.screen_dpi as i32;
        let _ = apply_display_now(w, h, d);
        let _ = crate::device::start_display_keeper(w, h, d);
    }
    jstring_out(&mut env, "")
}

/// Background display watchdog: reapply the saved resolution/rotation only
/// when the phone drifted (reboot, VM reset, another app changed it). Called
/// by the foreground service while monitoring and on boot.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_ensureDisplay<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let cfg = Config::load();
    let w = cfg.screen_width as i32;
    let h = cfg.screen_height as i32;
    let d = cfg.screen_dpi as i32;
    if w > 0 && h > 0 {
        if !display_matches(w, h, d) {
            let _ = apply_display_now(w, h, d);
        }
        // Always (re)start the keeper so an updated script replaces an old one.
        let _ = crate::device::start_display_keeper(w, h, d);
    }
    jstring_out(&mut env, "")
}

/// Cached root status summary for the UI ("root via ..." when ok).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_rootStatus<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let summary = crate::device::probe_root().summary();
    jstring_out(&mut env, &summary)
}

/// Probe root again (after the user grants it) and return the new summary.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_reprobeRoot<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let summary = crate::device::reprobe_root().summary();
    jstring_out(&mut env, &summary)
}

/// BootReceiver: open Monke MainActivity explicitly via `am start`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_openMonke<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let script = crate::device::open_monke_script();
    let _ = crate::device::run_on_this_device_timeout(&script, 15);
    jstring_out(&mut env, "")
}

/// Current resumed activity component (e.g. launcher vs free.nokaA/...).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_foregroundApp<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let cfg = Config::load();
    let pad = if cfg.pad_code.trim().is_empty() {
        "local".to_string()
    } else {
        cfg.pad_code.trim().to_string()
    };
    let fg = crate::device::foreground_component(&cfg, &pad);
    jstring_out(&mut env, fg.trim())
}

/// Clear display overrides back to the panel defaults.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_resetDisplay<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let _ = crate::device::stop_display_keeper();
    let script = "wm size reset; wm density reset; wm set-fix-to-user-rotation disabled; wm set-user-rotation free";
    match crate::device::run_on_this_device(script) {
        Ok(_) => {
            let rt = runtime();
            crate::state::log(
                &rt.shared,
                crate::model::Level::Action,
                "display reset to defaults".to_string(),
            );
            jstring_out(&mut env, "")
        }
        Err(e) => jstring_out(&mut env, &e),
    }
}

/// "online|total|rejoins|running" — the four numbers the UI shows.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_status<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let rt = runtime();
    let mut s = crate::state::lock(&rt.shared);
    // The dashboard asks before the engine starts; load the saved config so the
    // totals are real instead of zero.
    if s.config.accounts.is_empty() {
        s.config = Config::load();
    }
    let (online, mut total, rejoins, _) = crate::state::totals(&s);
    // `totals` counts runtime state, which is empty until the engine runs;
    // fall back to the configured accounts so the dashboard is truthful.
    if total == 0 {
        total = s.config.accounts.len();
    }
    let running = s.running;
    // Monitoring session uptime: resets only on startEngine (stop + start).
    let session_secs = if running {
        s.started.elapsed().as_secs()
    } else {
        0
    };
    // Engine stopped: no runtime rows, ask the logs who is actually in game.
    let online = if s.accounts.is_empty() {
        let pkgs: Vec<String> = s
            .config
            .accounts
            .iter()
            .map(|a| a.package_or_default().to_string())
            .collect();
        crate::device::client_states(&s.config, "local", &pkgs)
            .map(|st| {
                st.values()
                    .filter(|v| {
                    matches!(
                        v,
                        crate::device::ClientState::InGame
                            | crate::device::ClientState::Teleporting
                            | crate::device::ClientState::Backgrounded
                            | crate::device::ClientState::Starting
                    )
                })
                    .count()
            })
            .unwrap_or(0)
    } else {
        online
    };
    drop(s);
    jstring_out(
        &mut env,
        &format!("{online}|{total}|{rejoins}|{}|{session_secs}", u8::from(running)),
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_lastLog<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let rt = runtime();
    let line = {
        let s = crate::state::lock(&rt.shared);
        s.logs
            .last()
            .map(|l| format!("{} {}", l.level.tag().trim(), l.msg))
            .unwrap_or_default()
    };
    jstring_out(&mut env, &line)
}

/// Accounts for the dashboard, records separated by U+001E and fields by
/// U+001F: username, status, uptime, package.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_accounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let rt = runtime();
    let mut s = crate::state::lock(&rt.shared);
    if s.config.accounts.is_empty() {
        s.config = Config::load();
    }
    let mut out = String::new();
    // Before the engine runs there is no runtime state, so show what is
    // configured; otherwise the dashboard would claim there are no accounts.
    if s.accounts.is_empty() {
        // Engine stopped: still show the truth per client. The log-file check
        // tells a running client from a dead one without any engine.
        let pkgs: Vec<String> = s
            .config
            .accounts
            .iter()
            .map(|a| a.package_or_default().to_string())
            .collect();
        let states = crate::device::client_states(&s.config, "local", &pkgs)
            .unwrap_or_default();
        let exec_flag = if s.config.exec_check { "missing" } else { "" };
        for a in &s.config.accounts {
            let label = states
                .get(a.package_or_default())
                .map(|st| match st {
                    crate::device::ClientState::InGame => "In game",
                    crate::device::ClientState::Teleporting => "Teleporting",
                    crate::device::ClientState::Backgrounded => "Backgrounded",
                    crate::device::ClientState::Starting => "Starting",
                    crate::device::ClientState::Disconnected => "Disconnected",
                    crate::device::ClientState::Dead => "Offline",
                    crate::device::ClientState::Banned => "Banned",
                })
                .unwrap_or("Offline");
            if !out.is_empty() {
                out.push('\u{1e}');
            }
            out.push_str(&a.username);
            out.push('\u{1f}');
            out.push_str(label);
            out.push('\u{1f}');
            out.push('\u{1f}');
            out.push_str(&a.package);
            out.push('\u{1f}');
            out.push_str(exec_flag);
            out.push('\u{1f}');
        }
        drop(s);
        return jstring_out(&mut env, &out);
    }
    let show_exec = s.config.exec_check;
    for a in &s.accounts {
        if !out.is_empty() {
            out.push('\u{1e}');
        }
        out.push_str(&a.account.username);
        out.push('\u{1f}');
        let detail = a.detail.to_ascii_lowercase();
        let label = crate::state::account_label(a.status, &a.detail);
        let online_like = matches!(
            detail.as_str(),
            "in game" | "teleporting" | "backgrounded" | "starting"
        );
        out.push_str(label);
        out.push('\u{1f}');
        out.push_str(&a.uptime().unwrap_or_default());
        out.push('\u{1f}');
        out.push_str(&a.account.package);
        out.push('\u{1f}');
        // Executor pill only while the client is online-ish; hidden during
        // Launching/Restarting/Offline so it cannot flicker there.
        out.push_str(if !show_exec || !online_like {
            ""
        } else {
            match a.exec {
                Some(true) => "loaded",
                Some(false) => "missing",
                None => "",
            }
        });
        out.push('\u{1f}');
        out.push_str(&a.timer);
    }
    drop(s);
    jstring_out(&mut env, &out)
}

/// "avgMem|peakMem|memUsed|memTotal|load1|diskUsed|diskTotal|clients"
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_telemetry<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let rt = runtime();
    let s = crate::state::lock(&rt.shared);
    let mut avg = 0.0f32;
    let mut peak = 0.0f32;
    let (mut used, mut total) = (0u32, 0u32);
    let mut load = 0.0f32;
    let (mut du, mut dt) = (0.0f32, 0.0f32);
    let count = s.telemetry.len();
    for d in &s.telemetry {
        let scale = d.mem_total_mb as f32 / 100.0;
        let len = d.history.len().max(1) as f32;
        avg += d.history.iter().map(|x| x.mem * scale).sum::<f32>() / len;
        peak += d.history.iter().map(|x| x.mem * scale).fold(0.0, f32::max);
        used += d.mem_used_mb;
        total += d.mem_total_mb;
        load = d.load1;
        du += d.disk_used_gb;
        dt += d.disk_total_gb;
    }
    drop(s);
    let text = format!("{avg:.0}|{peak:.0}|{used}|{total}|{load:.2}|{du:.1}|{dt:.1}|{count}");
    jstring_out(&mut env, &text)
}

/// (last_total, last_idle, last_good_pct)
static CPU_LAST: std::sync::Mutex<(u64, u64, u64)> = std::sync::Mutex::new((0, 0, 0));

static RAM_USED_MB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RAM_SAMPLER: std::sync::Once = std::sync::Once::new();

fn ensure_ram_sampler() {
    RAM_SAMPLER.call_once(|| {
        std::thread::spawn(|| loop {
            let out = std::process::Command::new(crate::device::root_shell_name())
                .args(["-c", "dumpsys meminfo | grep 'Used RAM:' | head -1"])
                .output();
            if let Ok(o) = out {
                let text = String::from_utf8_lossy(&o.stdout);
                if let Some(line) = text.lines().next() {
                    if let Some(pos) = line.find("Used RAM:") {
                        let digits: String = line[pos + "Used RAM:".len()..]
                            .chars()
                            .skip_while(|c| c.is_whitespace())
                            .take_while(|c| c.is_ascii_digit() || *c == ',')
                            .filter(|c| *c != ',')
                            .collect();
                        if let Ok(kb) = digits.parse::<u64>() {
                            if kb > 0 {
                                RAM_USED_MB.store(
                                    kb / 1024,
                                    std::sync::atomic::Ordering::Relaxed,
                                );
                            }
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(4));
        });
    });
}

/// Fast live phone metrics for the dashboard (polled every 0.5 s, no shell):
/// "ram_used_mb|ram_total_mb|ram_pct|cpu_pct".
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_liveTelemetry<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    let mut free_kb: u64 = 0;
    let mut buffers_kb: u64 = 0;
    let mut cached_kb: u64 = 0;
    if let Ok(mem) = std::fs::read_to_string("/proc/meminfo") {
        for line in mem.lines() {
            let mut parts = line.split_whitespace();
            let key = parts.next().unwrap_or("");
            let val: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            match key {
                "MemTotal:" => total_kb = val,
                "MemAvailable:" => avail_kb = val,
                "MemFree:" => free_kb = val,
                "Buffers:" => buffers_kb = val,
                "Cached:" => cached_kb = val,
                _ => {}
            }
        }
    }
    if avail_kb == 0 {
        avail_kb = free_kb + buffers_kb + cached_kb;
    }
    let fallback_used_kb = total_kb.saturating_sub(avail_kb);
    // Android's own "Used RAM" (dumpsys meminfo, which includes app PSS and
    // kernel) is sampled on a background thread every 4s; MemAvailable is the
    // instant fallback until the first sample arrives.
    ensure_ram_sampler();
    let sampled_mb = RAM_USED_MB.load(std::sync::atomic::Ordering::Relaxed);
    let used_mb = if sampled_mb > 0 {
        sampled_mb
    } else {
        fallback_used_kb / 1024
    };
    let used_kb = used_mb.saturating_mul(1024);
    let total_mb = total_kb / 1024;
    // One-decimal percent so small memory changes are visible (stored as x10).
    let ram_pct10 = if total_kb > 0 {
        ((used_kb as f64) * 1000.0 / (total_kb as f64)).round() as u64
    } else {
        0
    };

    let mut cpu_pct: u64 = CPU_LAST
        .lock()
        .map(|g| g.2)
        .unwrap_or(0);
    // /proc/stat is not readable by apps on Android 10; fall back to the root
    // shell (vu/su) to read the first line.
    let stat_text = std::fs::read_to_string("/proc/stat").ok().or_else(|| {
        std::process::Command::new(crate::device::root_shell_name())
            .args(["-c", "head -1 /proc/stat"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    });
    if let Some(stat) = stat_text {
        if let Some(line) = stat.lines().next() {
            let vals: Vec<u64> = line
                .split_whitespace()
                .skip(1)
                .filter_map(|v| v.parse().ok())
                .collect();
            if vals.len() >= 4 {
                let total: u64 = vals.iter().sum();
                let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
                let mut last = CPU_LAST.lock().unwrap_or_else(|e| e.into_inner());
                if last.0 > 0 && total > last.0 {
                    let dt = total - last.0;
                    let di = idle.saturating_sub(last.1);
                    if dt >= 4 {
                        let pct =
                            ((dt.saturating_sub(di)) as f64 * 100.0 / dt as f64).round() as u64;
                        cpu_pct = pct.min(100);
                        last.2 = cpu_pct;
                    }
                }
                *last = (total, idle, last.2);
            }
        }
    }
    let text = format!("{used_mb}|{total_mb}|{ram_pct10}|{cpu_pct}");
    jstring_out(&mut env, &text)
}

/// Diagnostics for the config path: "path|exists|bytes|accounts|error".
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_debugConfig<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let path = Config::config_path();
    let text = std::fs::read_to_string(&path);
    let (bytes, parsed) = match &text {
        Ok(t) => (
            t.len(),
            match serde_json::from_str::<Config>(t) {
                Ok(c) => format!("{} accounts", c.accounts.len()),
                Err(e) => format!("parse error: {e}"),
            },
        ),
        Err(e) => (0, format!("read error: {e}")),
    };
    let msg = format!(
        "{}|exists={}|bytes={bytes}|{parsed}",
        path.display(),
        path.exists()
    );
    log::warn!("config check: {msg}");
    jstring_out(&mut env, &msg)
}

/// Log entries, newest last: "at\u001flevel\u001fmsg" joined by \u001e.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_logs<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let rt = runtime();
    let s = crate::state::lock(&rt.shared);
    let mut out = String::new();
    for e in s.logs.iter().rev().take(120).rev() {
        if !out.is_empty() {
            out.push('\u{1e}');
        }
        out.push_str(&e.at);
        out.push('\u{1f}');
        out.push_str(e.level.tag().trim());
        out.push('\u{1f}');
        out.push_str(&e.msg);
    }
    drop(s);
    jstring_out(&mut env, &out)
}

/// The saved config as JSON, so the Settings tab can show real values.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_configJson<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let cfg = Config::load();
    let text = serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".into());
    jstring_out(&mut env, &text)
}

/// Persist a full config JSON, returning "" on success.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_saveConfig<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    json: jni::objects::JString<'l>,
) -> jstring {
    let text: String = match env.get_string(&json) {
        Ok(v) => v.into(),
        Err(e) => return jstring_out(&mut env, &format!("bad json arg: {e}")),
    };
    let cfg: Config = match serde_json::from_str(&text) {
        Ok(c) => c,
        Err(e) => return jstring_out(&mut env, &format!("invalid config: {e}")),
    };
    let rt = runtime();
    {
        let mut s = crate::state::lock(&rt.shared);
        s.config = cfg.clone();
    }
    match cfg.save() {
        Ok(()) => {
            crate::state::log(&rt.shared, crate::model::Level::Ok, "settings saved");
            jstring_out(&mut env, "")
        }
        Err(e) => jstring_out(&mut env, &format!("write failed: {e}")),
    }
}

/// Accounts found on this phone: "username\u001fuser_id\u001fpackage" joined by \u001e.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_detectAccounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let cfg = Config::load();
    let pad = cfg.pad_code.trim().to_string();
    let found = crate::device::detect_accounts(&cfg, &pad);
    let mut out = String::new();
    if let Ok(list) = found {
        for d in list {
            if !out.is_empty() {
                out.push('\u{1e}');
            }
            out.push_str(&d.username);
            out.push('\u{1f}');
            out.push_str(&d.user_id);
            out.push('\u{1f}');
            out.push_str(&d.package);
        }
    }
    jstring_out(&mut env, &out)
}

/// Manual controls from the Accounts list. These work whether or not the
/// engine is running; when it is, the engine's own bookkeeping is updated.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_launchAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let rt = runtime();
    let cfg = Config::load();
    let account = {
        let s = crate::state::lock(&rt.shared);
        s.accounts
            .iter()
            .map(|a| a.account.clone())
            .chain(s.config.accounts.iter().cloned())
            .find(|a| a.username.eq_ignore_ascii_case(&name))
    };
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let server = cfg.effective_server(&account);
    let pkg = account.package_or_default().to_string();
    let cmd = crate::device::launch_sequence(&cfg, &pkg, &server);
    crate::state::log(&rt.shared, crate::model::Level::Action, format!("manual launch {name}"));
    match crate::device::run_on_this_device(&cmd) {
        Ok(_) => {
            let mut s = crate::state::lock(&rt.shared);
            if let Some(rt) = s
                .accounts
                .iter_mut()
                .find(|r| r.account.username.eq_ignore_ascii_case(&name))
            {
                rt.status = crate::model::Status::Launching;
                rt.detail = "manual start".into();
                rt.restarting = false;
                rt.disconnect_since = None;
                rt.backgrounded_since = None;
                rt.starting_since = None;
                rt.launching_since = Some(std::time::Instant::now());
                rt.launch_extra_s = 0;
                rt.exec = None;
                rt.timer.clear();
            }
            drop(s);
            jstring_out(&mut env, "")
        }
        Err(e) => {
            crate::state::log(&rt.shared, crate::model::Level::Error, format!("manual launch {name} failed: {e}"));
            jstring_out(&mut env, &e)
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_stopAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let rt = runtime();
    let cfg = Config::load();
    let account = {
        let s = crate::state::lock(&rt.shared);
        s.accounts
            .iter()
            .map(|a| a.account.clone())
            .chain(s.config.accounts.iter().cloned())
            .find(|a| a.username.eq_ignore_ascii_case(&name))
    };
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let pkg = account.package_or_default();
    let cmd = crate::device::kill_script(&cfg, pkg);
    crate::state::log(&rt.shared, crate::model::Level::Action, format!("manual stop {name}"));
    let res = crate::device::run_on_this_device(&cmd);
    let gone = crate::device::run_on_this_device(&format!("pidof {pkg} 2>/dev/null"))
        .map(|o| o.trim().is_empty())
        .unwrap_or(false);
    let res = if res.is_err() && gone { Ok(String::new()) } else { res };
    match res {
        Ok(_) => {
            let mut s = crate::state::lock(&rt.shared);
            if let Some(rt) = s
                .accounts
                .iter_mut()
                .find(|r| r.account.username.eq_ignore_ascii_case(&name))
            {
                rt.status = crate::model::Status::Idle;
                rt.detail = "stopped manually".into();
                rt.restarting = false;
                rt.disconnect_since = None;
                rt.backgrounded_since = None;
                rt.starting_since = None;
                rt.launching_since = None;
                rt.exec = None;
                rt.timer.clear();
            }
            drop(s);
            jstring_out(&mut env, "")
        }
        Err(e) => {
            crate::state::log(&rt.shared, crate::model::Level::Error, format!("manual stop {name} failed: {e}"));
            jstring_out(&mut env, &e)
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_rejoinAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let rt = runtime();
    let cfg = Config::load();
    // Engine running: use the real rejoin flow (bookkeeping, webhook, wait).
    let idx = {
        let s = crate::state::lock(&rt.shared);
        s.accounts
            .iter()
            .position(|a| a.account.username.eq_ignore_ascii_case(&name))
    };
    if let Some(idx) = idx {
        crate::engine::rejoin_now(cfg, rt.shared.clone(), idx);
        return jstring_out(&mut env, "");
    }
    // No engine: plain stop + launch.
    let account = {
        let s = crate::state::lock(&rt.shared);
        s.config
            .accounts
            .iter()
            .find(|a| a.username.eq_ignore_ascii_case(&name))
            .cloned()
    };
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let pkg = account.package_or_default().to_string();
    let cmd = crate::device::join_command(&cfg, &pkg, &cfg.effective_server(&account), true);
    crate::state::log(&rt.shared, crate::model::Level::Action, format!("manual rejoin {name}"));
    match crate::device::run_on_this_device(&cmd) {
        Ok(_) => jstring_out(&mut env, ""),
        Err(e) => jstring_out(&mut env, &e),
    }
}

/// Force-stop the client now. While the engine runs the account stays
/// monitored and is relaunched on the next cycle (unlike Stop, which pauses).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_killAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let rt = runtime();
    let account = {
        let s = crate::state::lock(&rt.shared);
        s.accounts
            .iter()
            .map(|a| a.account.clone())
            .chain(s.config.accounts.iter().cloned())
            .find(|a| a.username.eq_ignore_ascii_case(&name))
    };
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let pkg = account.package_or_default();
    let cfg = Config::load();
    let cmd = crate::device::kill_script(&cfg, pkg);
    crate::state::log(&rt.shared, crate::model::Level::Action, format!("manual kill {name}"));
    let res = crate::device::run_on_this_device(&cmd);
    let gone = crate::device::run_on_this_device(&format!("pidof {pkg} 2>/dev/null"))
        .map(|o| o.trim().is_empty())
        .unwrap_or(false);
    if res.is_ok() || gone {
        let mut s = crate::state::lock(&rt.shared);
        if let Some(r) = s
            .accounts
            .iter_mut()
            .find(|r| r.account.username.eq_ignore_ascii_case(&name))
        {
            r.status = crate::model::Status::Offline;
            r.detail = "killed manually".into();
            r.restarting = false;
            r.disconnect_since = None;
            r.backgrounded_since = None;
            r.starting_since = None;
            r.launching_since = None;
            r.exec = None;
            r.timer.clear();
        }
        drop(s);
        jstring_out(&mut env, "")
    } else {
        let e = res.unwrap_err();
        crate::state::log(
            &rt.shared,
            crate::model::Level::Error,
            format!("manual kill {name} failed: {e}"),
        );
        jstring_out(&mut env, &e)
    }
}

/// Pauses engine launches/restarts while a manual logout is in progress.
struct LogoutPause;
impl LogoutPause {
    fn new() -> Self {
        crate::engine::LOGOUT_IN_PROGRESS.store(true, Ordering::SeqCst);
        Self
    }
}
impl Drop for LogoutPause {
    fn drop(&mut self) {
        crate::engine::LOGOUT_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

/// Log out one account on its client, relaunch it to the login page, and
/// remove the account from the configured list before touching the client so
/// the engine cannot race a deep link over the login page.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_logoutAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let rt = runtime();
    let cfg = Config::load();
    let account = {
        let s = crate::state::lock(&rt.shared);
        s.accounts
            .iter()
            .map(|a| a.account.clone())
            .chain(s.config.accounts.iter().cloned())
            .find(|a| a.username.eq_ignore_ascii_case(&name))
    };
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let pkg = account.package_or_default().to_string();
    let _pause = LogoutPause::new();

    // Remove from config/shared FIRST: the engine loop stops seeing this
    // account before the client is stopped and relaunched to the login page.
    let mut next_cfg = Config::load();
    let before = next_cfg.accounts.len();
    next_cfg.accounts.retain(|a| {
        !a.username.eq_ignore_ascii_case(&name) && !a.package.eq_ignore_ascii_case(&pkg)
    });
    if next_cfg.accounts.len() != before {
        if let Err(e) = next_cfg.save() {
            return jstring_out(&mut env, &e);
        }
    }
    {
        let mut s = crate::state::lock(&rt.shared);
        s.config = next_cfg.clone();
        crate::state::sync_accounts(&mut s, &next_cfg.accounts);
    }
    crate::state::log(
        &rt.shared,
        crate::model::Level::Action,
        format!("manual logout {name} ({pkg})"),
    );
    let cmd = crate::device::logout_script(&cfg, &pkg);
    if let Err(e) = crate::device::run_on_this_device(&cmd) {
        // Put the account back if we could not touch the client.
        let _ = cfg.save();
        {
            let mut s = crate::state::lock(&rt.shared);
            s.config = cfg.clone();
            crate::state::sync_accounts(&mut s, &cfg.accounts);
        }
        crate::state::log(
            &rt.shared,
            crate::model::Level::Error,
            format!("manual logout {name} failed: {e}"),
        );
        return jstring_out(&mut env, &e);
    }
    crate::state::log(
        &rt.shared,
        crate::model::Level::Action,
        format!("account logged out: {name} ({pkg}) - client at login page"),
    );
    jstring_out(&mut env, "")
}

/// Log out every configured account/client, relaunch each to the login page,
/// and clear the configured account list before touching any client.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_logoutAllAccounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let rt = runtime();
    let cfg = Config::load();
    let mut pkgs: Vec<String> = Vec::new();
    for a in &cfg.accounts {
        let p = a.package_or_default().trim().to_string();
        if !p.is_empty() && !pkgs.contains(&p) {
            pkgs.push(p);
        }
    }
    if pkgs.is_empty() {
        return jstring_out(&mut env, "no accounts");
    }
    let _pause = LogoutPause::new();
    let mut next_cfg = cfg.clone();
    next_cfg.accounts.clear();
    if let Err(e) = next_cfg.save() {
        return jstring_out(&mut env, &e);
    }
    {
        let mut s = crate::state::lock(&rt.shared);
        s.config = next_cfg.clone();
        crate::state::sync_accounts(&mut s, &next_cfg.accounts);
    }
    // 1) stop + clear auth for every client first
    for pkg in &pkgs {
        crate::state::log(
            &rt.shared,
            crate::model::Level::Action,
            format!("manual logout all: {pkg}"),
        );
        let cmd = crate::device::logout_only_script(&cfg, pkg);
        if let Err(e) = crate::device::run_on_this_device(&cmd) {
            crate::state::log(
                &rt.shared,
                crate::model::Level::Error,
                format!("manual logout all {pkg} failed: {e}"),
            );
            return jstring_out(&mut env, &format!("{pkg}: {e}"));
        }
    }
    // 2) then relaunch every client explicitly to LauncherAliasMain
    for pkg in &pkgs {
        let cmd = crate::device::login_launch_script(pkg);
        if let Err(e) = crate::device::run_on_this_device(&cmd) {
            crate::state::log(
                &rt.shared,
                crate::model::Level::Error,
                format!("manual logout all relaunch {pkg} failed: {e}"),
            );
            return jstring_out(&mut env, &format!("{pkg}: {e}"));
        }
    }
    crate::state::log(
        &rt.shared,
        crate::model::Level::Action,
        "all accounts logged out - all clients relaunched to LauncherAliasMain".to_string(),
    );
    jstring_out(&mut env, "")
}

/// Background account sync, called from the Kotlin polling coroutine (IO).
/// Returns "count|place" so the caller can log it cheaply.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_syncAccounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let rt = runtime();
    sync_accounts(&rt.shared);
    let s = crate::state::lock(&rt.shared);
    let text = format!("{}|{}", s.config.accounts.len(), s.config.default_server);
    drop(s);
    jstring_out(&mut env, &text)
}

/// Delete one configured account (Accounts tab Delete button).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_deleteAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let rt = runtime();
    let mut cfg = Config::load();
    let before = cfg.accounts.len();
    cfg.accounts
        .retain(|a| !a.username.eq_ignore_ascii_case(&name));
    if cfg.accounts.len() == before {
        return jstring_out(&mut env, "unknown account");
    }
    if let Err(e) = cfg.save() {
        return jstring_out(&mut env, &e);
    }
    {
        let mut s = crate::state::lock(&rt.shared);
        s.config = cfg.clone();
        crate::state::sync_accounts(&mut s, &cfg.accounts);
    }
    crate::state::log(
        &rt.shared,
        crate::model::Level::Action,
        format!("account removed: {name}"),
    );
    jstring_out(&mut env, "")
}

/// The built-in defaults as JSON, for the "Restore defaults" button.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_defaultConfig<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let text = serde_json::to_string(&Config::default()).unwrap_or_else(|_| "{}".into());
    jstring_out(&mut env, &text)
}
