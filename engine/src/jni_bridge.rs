//! JNI surface for the Kotlin app (`com.monke.tool.Native`).
//!
//! Kotlin owns everything that needs a Looper — foreground service, ongoing
//! notification, floating overlay — while this side owns the rejoin engine:
//! root shell probing, client detection and the launch/rejoin loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use jni::objects::JClass;
use jni::sys::{jboolean, jint, jstring};
use jni::JNIEnv;

use crate::engine::Engine;
use crate::model::Config;
use crate::state::{Shared, SharedRef};

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_startStatsBroker<'l>(mut env:JNIEnv<'l>,_:JClass<'l>,exe:jni::objects::JString<'l>,socket:jni::objects::JString<'l>,uid:jint,build:jint)->jstring {
    let e:String=env.get_string(&exe).map(|s|s.into()).unwrap_or_default();
    let s:String=env.get_string(&socket).map(|s|s.into()).unwrap_or_default();
    let result=crate::proc_broker::start(&e,&s,uid.max(0) as u32,build.max(0) as u32).err().unwrap_or_default();
    jstring_out(&mut env,&result)
}

struct Runtime {
    shared: SharedRef,
    engine: Option<Engine>,
}

static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();

/// The runtime lock guards only the engine handle. Hold it for a field read or
/// swap, never across a shell call: every UI poll needs the shared state, and a
/// 120 s root-shell timeout under this lock froze the whole dashboard.
fn runtime() -> MutexGuard<'static, Runtime> {
    RUNTIME
        .get_or_init(|| {
            crate::journal::open(&Config::data_dir());
            let shared: SharedRef = Arc::new(Mutex::new(Shared::default()));
            Mutex::new(Runtime {
                shared,
                engine: None,
            })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Clone of the shared-state handle, with the runtime lock already released.
fn shared_ref() -> SharedRef {
    runtime().shared.clone()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_renderAdapterTargets<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    let shared = shared_ref();
    let out = crate::state::render_adapter_targets(&crate::state::lock(&shared));
    jstring_out(&mut env, &out)
}

fn engine_running() -> bool {
    runtime().engine.is_some()
}

/// Set while `startEngine` is between its checks and the engine handle being
/// stored, so a double tap cannot start two engines.
static STARTING: AtomicBool = AtomicBool::new(false);

/// How often the Android engine rescans appStorage and reloads the config
/// while monitoring. Kept in step with the poll interval so a manual logout or
/// a fresh sign-in is picked up within one loop instead of after a delay.
const SYNC_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// Apply one sync pass to a config. Returns true when anything changed.
/// - a package changed account (username / user_id) -> update that account
/// - a new client package appeared -> add it
/// - an uninstalled package -> remove it
/// - the default place is empty -> adopt the place a client is in
fn apply_sync(
    cfg: &mut Config,
    detected: Option<&[crate::device::DetectedApp]>,
    gone: &[String],
    place: Option<&str>,
    pad: &str,
) -> bool {
    let mut changed = false;
    if let Some(found) = detected {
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
                        skip: false,
                        username: d.username.clone(),
                        user_id: d.user_id.clone(),
                        package: d.package.clone(),
                        server: String::new(),
                        pad_code: pad.to_string(),
                    });
                    changed = true;
                }
            }
        }
    }
    if !gone.is_empty() {
        let before = cfg.accounts.len();
        cfg.accounts
            .retain(|a| !gone.contains(&a.package_or_default().trim().to_string()));
        changed |= cfg.accounts.len() != before;
    }
    if let Some(p) = place {
        if cfg.default_server.trim().is_empty() && !cfg.accounts.is_empty() {
            cfg.default_server = p.to_string();
            changed = true;
        }
    }
    if cfg.pad_code.trim().is_empty() {
        cfg.pad_code = pad.to_string();
        changed = true;
    }
    changed
}

/// Keep the saved accounts in step with the clients on this phone.
///
/// All shell work (account scan, package check, place probe) runs first with
/// no lock held; only the final merge into the config file is serialized
/// through `Config::update`, so Settings edits made meanwhile are kept.
pub(crate) fn sync_accounts(shared: &SharedRef) {
    use std::time::Instant;
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    static GONE: Mutex<Option<crate::device::Uninstalled>> = Mutex::new(None);

    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = *last {
            if t.elapsed() < SYNC_EVERY {
                return;
            }
        }
        *last = Some(Instant::now());
    }

    // A log out takes the account off the list first and deletes the login
    // seconds later. A scan in between would put the account back for good.
    let Some(mark) = crate::engine::logout_mark() else { return };
    let current = || crate::engine::logout_mark() == Some(mark);

    let snap = Config::load();
    let pad = if snap.pad_code.trim().is_empty() {
        "local".to_string()
    } else {
        snap.pad_code.trim().to_string()
    };

    // A successful scan may legitimately be empty (no clients); transient
    // shell failures are retried inside detect_accounts. Only add valid
    // entries; never remove accounts just because a scan missed them.
    let mut detected = crate::device::detect_accounts(&snap, &pad).ok();

    // An uninstalled client takes its account along, also while monitoring. A
    // login it left behind must not bring the account back.
    let gone: Vec<String> = {
        let mut pkgs: Vec<String> = snap.accounts.iter().map(|a| a.package_or_default().trim().to_string()).collect();
        pkgs.extend(detected.iter().flatten().map(|d| d.package.clone()));
        pkgs.sort();
        pkgs.dedup();
        let mut looks = GONE.lock().unwrap_or_else(|e| e.into_inner());
        let looks = looks.get_or_insert_with(Default::default);
        looks.look(&snap, &pad, &pkgs);
        looks.gone()
    };
    if let Some(found) = &mut detected {
        found.retain(|d| !gone.contains(&d.package));
    }

    let mut place: Option<String> = None;
    if snap.default_server.trim().is_empty() && !snap.accounts.is_empty() {
        let pkgs: Vec<String> = snap.accounts.iter().map(|a| a.package.clone()).collect();
        if let Ok(probes) = crate::device::client_probes(&snap, &pad, &pkgs) {
            let mut names: Vec<&String> = probes.keys().collect();
            names.sort();
            place = names
                .iter()
                .filter_map(|n| probes.get(*n))
                .find(|p| !p.place_id.is_empty() && p.place_id != "0")
                .map(|p| p.place_id.clone());
        }
    }

    // Write only when something actually differs (dry run on the snapshot).
    let mut dry = snap.clone();
    let would_change = apply_sync(&mut dry, detected.as_deref(), &gone, place.as_deref(), &pad);
    let cfg = if would_change {
        match Config::update(|c| current() && apply_sync(c, detected.as_deref(), &gone, place.as_deref(), &pad)) {
            Ok((_, false)) => return,
            Ok((c, true)) => {
                log::info!(
                    "accounts synced: {} account(s), place {}",
                    c.accounts.len(),
                    c.default_server
                );
                c
            }
            Err(e) => {
                log::warn!("account sync save failed: {e}");
                dry
            }
        }
    } else {
        // Not `snap`: it is from before the shell work, and Start or Stop may have been tapped since.
        Config::load()
    };

    let mut guard = crate::state::lock(shared);
    if !current() {
        return;
    }
    crate::state::mirror_accounts(&mut guard, &cfg.accounts);
    let left: Vec<String> = guard
        .config
        .accounts
        .iter()
        .filter(|a| gone.iter().any(|g| g == a.package_or_default()) && !cfg.accounts.iter().any(|b| b.package == a.package))
        .map(|a| format!("{} removed: its client {} was uninstalled", a.username, a.package_or_default()))
        .collect();
    guard.config = cfg;
    drop(guard);
    for text in left {
        crate::state::log(shared, crate::model::Level::Action, text);
    }
}

/// Client states while the engine is stopped, for `status` and `accounts`.
/// Both are polled back to back every second; one probe serves both.
fn stopped_states(
    cfg: &Config,
) -> std::collections::HashMap<String, crate::device::ClientState> {
    use std::time::{Duration, Instant};
    type Cache = Option<(
        Instant,
        Vec<String>,
        std::collections::HashMap<String, crate::device::ClientState>,
    )>;
    static CACHE: Mutex<Cache> = Mutex::new(None);
    let mut pkgs: Vec<String> = cfg
        .accounts
        .iter()
        .map(|a| a.package_or_default().to_string())
        .collect();
    pkgs.sort();
    pkgs.dedup();
    if pkgs.is_empty() {
        return std::collections::HashMap::new();
    }
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let now = crate::device::client_changes();
    let same = SEEN.swap(now, Ordering::SeqCst) == now;
    if let Some((at, key, states)) = cache.as_ref() {
        if same && at.elapsed() < Duration::from_secs(4) && *key == pkgs {
            return states.clone();
        }
    }
    let states = crate::device::client_states(cfg, "local", &pkgs).unwrap_or_default();
    *cache = Some((Instant::now(), pkgs, states.clone()));
    states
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
///
/// `resume` is for recovering monitoring that was already on (process killed,
/// APK updated): clients still in a game are adopted instead of being killed
/// and relaunched.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_startEngine<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    resume: jboolean,
) -> jstring {
    init_logging();
    if engine_running() || STARTING.swap(true, Ordering::SeqCst) {
        return jstring_out(&mut env, "");
    }
    struct StartingFlag;
    impl Drop for StartingFlag {
        fn drop(&mut self) {
            STARTING.store(false, Ordering::SeqCst);
        }
    }
    let _starting = StartingFlag;
    cancel_open_all();
    let resume = resume != 0;
    crate::journal::note(&format!("monitoring is asked to start (resume={resume})"));
    let shared = shared_ref();

    // Shell work first, with no lock held.
    sync_accounts(&shared);
    if !crate::device::have_root() {
        crate::device::reprobe_root();
    }
    if !crate::device::have_root() {
        let info = crate::device::probe_root().summary();
        crate::journal::note(&format!("not started, root required: {info}"));
        return jstring_out(&mut env, &format!("root required: {info}"));
    }
    // Sorted here and not while monitoring runs: the engine finds its rows by
    // position. The pause keeps out a scan that still has the old order.
    let pause = crate::engine::LogoutPause::begin();
    let sorted = Config::update(|c| {
        // Every account was stopped one by one: a start means all of them again.
        if c.watches_nobody() {
            c.watch_all();
        }
        c.sort_accounts();
    });
    let cfg = sorted.map_or_else(|_| Config::load(), |(c, ())| c);
    if cfg.accounts.is_empty() {
        crate::journal::note("not started, no accounts configured");
        return jstring_out(&mut env, "no accounts configured");
    }

    {
        let mut s = crate::state::lock(&shared);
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
    drop(pause);
    // Going on after Android ended Monke is no new start.
    if !resume {
        crate::engine::tell_started(&cfg, &shared);
    }
    let engine = Engine::start(cfg, shared.clone(), resume);
    runtime().engine = Some(engine);
    log::info!("engine started from kotlin (resume={resume})");
    jstring_out(&mut env, "")
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_stopEngine<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    cancel_open_all();
    let engine = runtime().engine.take();
    // Closing the clients takes a while, and the process may end meanwhile.
    crate::journal::note("monitoring is asked to stop");
    if let Some(engine) = engine {
        let cfg = crate::state::lock(&shared_ref()).config.clone();
        crate::engine::tell_stopped(&cfg, &shared_ref());
        engine.signal_stop();
        engine.stop_async();
    }
    let shared = shared_ref();
    // Stopping monitoring closes every Roblox client of the list.
    let cfg = {
        let s = crate::state::lock(&shared);
        if s.config.accounts.is_empty() {
            None
        } else {
            Some(s.config.clone())
        }
    }
    .unwrap_or_else(Config::load);
    let pkgs: Vec<String> = cfg
        .accounts
        .iter()
        .map(|a| a.package_or_default().trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if !pkgs.is_empty() {
        let mut res = crate::device::close_clients(&cfg, &cfg.pad_code, &pkgs);
        // A launch that was already under way opens its client after the close
        // above: let it finish, then close again.
        if crate::engine::launch_in_flight() {
            crate::engine::wait_launches_done(LAUNCH_WAIT_MAX);
            res = crate::device::close_clients(&cfg, &cfg.pad_code, &pkgs);
        }
        match res {
            Ok(()) => crate::state::log(
                &shared,
                crate::model::Level::Action,
                format!("monitoring stopped: closed {} client(s)", pkgs.len()),
            ),
            Err(e) => crate::state::log(
                &shared,
                crate::model::Level::Error,
                format!("monitoring stopped, but not every client closed: {e}"),
            ),
        }
    }
    {
        // Drop the engine's runtime rows: with the engine stopped the UI asks
        // the logs for each client's state instead of showing stale statuses.
        let mut s = crate::state::lock(&shared);
        s.running = false;
        s.accounts.clear();
    }
    crate::state::clear_runtime_state();
    jstring_out(&mut env, "")
}

/// Applies the logical landscape resolution with `wm size` / `wm density`.
/// The base override is the portrait pair (min x max) because the Kotlin
/// orientation overlay rotates the display to landscape.
fn apply_display_now(width: i32, height: i32, smallest_width_dp: i32) -> Result<String, String> {
    if width <= 0 || height <= 0 {
        return Err("resolution not set".to_string());
    }
    let (base_w, base_h) = if width <= height {
        (width, height)
    } else {
        (height, width)
    };
    let mut parts = vec![
        format!("wm size {base_w}x{base_h}"),
        "wm set-fix-to-user-rotation disabled".to_string(),
        "wm set-user-rotation free".to_string(),
    ];
    let mut note = String::new();
    if smallest_width_dp > 0 {
        let d = ((base_w as f64) * 160.0 / (smallest_width_dp as f64)).round() as i32;
        parts.push(format!("wm density {d}"));
        note = format!(" (sw {smallest_width_dp}dp)");
    }
    let script = parts.join("; ");
    crate::device::run_on_this_device(&script)?;
    Ok(format!("{script}{note}"))
}

/// True when the phone already has the configured size and density.
fn display_matches(width: i32, height: i32, smallest_width_dp: i32) -> bool {
    if width <= 0 || height <= 0 {
        return true;
    }
    let (base_w, base_h) = if width <= height {
        (width, height)
    } else {
        (height, width)
    };
    let want_dpi = (smallest_width_dp > 0)
        .then(|| ((base_w as f64) * 160.0 / (smallest_width_dp as f64)).round() as i32);
    // Not every phone prints an override (it may have this size anyway), and a
    // failed read is no reason to set the screen again.
    crate::device::run_on_this_device("wm size; wm density")
        .ok()
        .and_then(|out| crate::screens::PhoneScreen::parse(&out))
        .is_none_or(|s| (s.w, s.h) == (base_w, base_h) && want_dpi.is_none_or(|d| d == s.dpi))
}

/// Apply a display resolution override from the settings screen.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_applyDisplay<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    width: jint,
    height: jint,
    smallest_width_dp: jint,
) -> jstring {
    init_logging();
    if width > 0 && height > 0 {
        let cfg = match Config::update(|cfg| {
            cfg.screen_width = width.max(0) as u32;
            cfg.screen_height = height.max(0) as u32;
            cfg.screen_dpi = smallest_width_dp.max(0) as u32;
        }) {
            Ok((cfg, ())) => cfg,
            Err(e) => return jstring_out(&mut env, &format!("save failed: {e}")),
        };
        let shared = shared_ref();
        crate::state::lock(&shared).config = cfg;
    }
    match apply_display_now(width, height, smallest_width_dp) {
        Ok(desc) => {
            let shared = shared_ref();
            crate::state::log(
                &shared,
                crate::model::Level::Action,
                format!("display set: {desc}"),
            );
            jstring_out(&mut env, "")
        }
        Err(e) => jstring_out(&mut env, &e),
    }
}


/// Background display watchdog: reapply the saved resolution only when the
/// phone drifted (reboot, VM reset, another app changed it).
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
    if w > 0 && h > 0 && !display_matches(w, h, d) {
        let _ = apply_display_now(w, h, d);
    }
    jstring_out(&mut env, "")
}

/// Android runs a newly installed app interpreted for days. This has it compiled at once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_compileApp<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let out = crate::device::run_on_this_device_timeout("cmd package compile -m speed com.monke.tool 2>&1", 600);
    let said = match out {
        Ok(o) if o.contains("Success") => String::new(),
        Ok(o) => o.trim().chars().take(160).collect(),
        Err(e) => e,
    };
    jstring_out(&mut env, &said)
}

/// Clear display overrides back to the panel defaults.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_resetDisplay<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let script = "wm size reset; wm density reset; wm set-fix-to-user-rotation disabled; wm set-user-rotation free";
    match crate::device::run_on_this_device(script) {
        Ok(_) => {
            let shared = shared_ref();
            crate::state::log(
                &shared,
                crate::model::Level::Action,
                "display reset to defaults".to_string(),
            );
            jstring_out(&mut env, "")
        }
        Err(e) => jstring_out(&mut env, &e),
    }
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


/// "online|total|rejoins|running" — the four numbers the UI shows.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_status<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let shared = shared_ref();
    let mut s = crate::state::lock(&shared);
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
    // The probe is a shell call, so it runs after the state lock is released.
    let stopped_cfg = s.accounts.is_empty().then(|| s.config.clone());
    drop(s);
    let online = match stopped_cfg {
        Some(cfg) => stopped_states(&cfg)
            .values()
            .filter(|v| {
                matches!(
                    v,
                    crate::device::ClientState::InGame
                        | crate::device::ClientState::Teleporting
                        | crate::device::ClientState::Backgrounded
                        | crate::device::ClientState::Starting
                )
            })
            .count(),
        None => online,
    };
    jstring_out(
        &mut env,
        &format!("{online}|{total}|{rejoins}|{}|{session_secs}", u8::from(running)),
    )
}


/// Accounts for the dashboard, records separated by U+001E and fields by
/// U+001F: username, status, uptime, package, executor, timer, open, outside
/// its own screen, FPS the executor measured.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_accounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let shared = shared_ref();
    Config::save_new_defaults();
    crate::locks::watch(shared.clone());
    // Whether each client is really open: a locked or stopped account can be
    // either. A shell call at times, so before the lock.
    let seen = crate::clients::overview(&Config::load());
    let find = |a: &crate::model::Account| seen.iter().find(|c| c.pkg == a.package_or_default());
    let is_open = |a: &crate::model::Account| find(a).is_some_and(|c| c.open);
    let open_flag = |a: &crate::model::Account| format!("\u{1f}{}\u{1f}{}", u8::from(is_open(a)), u8::from(find(a).is_some_and(|c| c.outside)));
    let mut s = crate::state::lock(&shared);
    if s.config.accounts.is_empty() {
        s.config = Config::load();
    }
    let mut out = String::new();
    // Before the engine runs there is no runtime state, so show what is
    // configured; otherwise the dashboard would claim there are no accounts.
    if s.accounts.is_empty() {
        // Engine stopped: still show the truth per client. The probe is a
        // shell call, so it runs after the state lock is released.
        let cfg = s.config.clone();
        drop(s);
        let states = stopped_states(&cfg);
        // No engine means no executor check is running: show no executor pill
        // rather than a "not loaded" that nothing is measuring.
        let exec_flag = "";
        for a in &cfg.accounts {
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
            let label = match crate::locks::block(&a.username) {
                Some(b) if label != "In game" => crate::state::account_label(crate::model::Status::Failed, b.detail()),
                _ => label,
            };
            let label = crate::state::shown_label(&a.username, label, is_open(a), false);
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
            out.push_str(&open_flag(a));
        }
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
        let label = crate::state::shown_label(&a.account.username, label, is_open(&a.account), true);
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
        out.push_str(&open_flag(&a.account));
        out.push('\u{1f}');
        if let Some(fps) = a.fps.filter(|_| online_like) {
            out.push_str(&fps.to_string());
        }
        // Whether monitoring looks after it now, and whether it was told not to.
        let watched = s.running && !a.account.skip && a.status != crate::model::Status::Idle;
        out.push_str(&format!("\u{1f}{}\u{1f}{}", u8::from(watched), u8::from(a.account.skip)));
    }
    drop(s);
    jstring_out(&mut env, &out)
}


/// (last_total, last_idle, last_good_pct)
static CPU_LAST: std::sync::Mutex<(u64, u64, u64)> = std::sync::Mutex::new((0, 0, 0));

/// Live phone metrics (polled every 3 s while Monke is on screen):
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
    // Not Android's own "Used RAM": `dumpsys meminfo` measures every process
    // for that, which takes seconds of CPU time with several games open.
    let used_kb = total_kb.saturating_sub(avail_kb);
    let used_mb = used_kb / 1024;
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
        crate::device::shell_command(crate::device::root_shell_name(), "head -1 /proc/stat")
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


/// Log entries, newest last: "at\u001flevel\u001fmsg" joined by \u001e.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_logs<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let shared = shared_ref();
    let s = crate::state::lock(&shared);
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

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_saveSettings<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    json: jni::objects::JString<'l>,
) -> jstring {
    let text: String = match env.get_string(&json) {
        Ok(v) => v.into(),
        Err(e) => return jstring_out(&mut env, &format!("bad json arg: {e}")),
    };
    let incoming = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(serde_json::Value::Object(m)) => m,
        Ok(_) => return jstring_out(&mut env, "invalid settings: not an object"),
        Err(e) => return jstring_out(&mut env, &format!("invalid settings: {e}")),
    };
    match Config::update(|cfg| cfg.merge_settings(&incoming)) {
        Ok((cfg, Ok(()))) => {
            crate::state::lock(&shared_ref()).config = cfg;
            jstring_out(&mut env, "")
        }
        Ok((_, Err(e))) => jstring_out(&mut env, &e),
        Err(e) => jstring_out(&mut env, &format!("write failed: {e}")),
    }
}

/// Add a client found by the phone scan. "" on success (also when the
/// package is already configured).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_addAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
    user_id: jni::objects::JString<'l>,
    package: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let user: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let uid: String = env.get_string(&user_id).map(|v| v.into()).unwrap_or_default();
    let pkg: String = env.get_string(&package).map(|v| v.into()).unwrap_or_default();
    if user.trim().is_empty() || pkg.trim().is_empty() {
        return jstring_out(&mut env, "missing username or package");
    }
    let res = Config::update(|cfg| {
        if cfg
            .accounts
            .iter()
            .any(|a| a.package == pkg || a.username.eq_ignore_ascii_case(&user))
        {
            return false;
        }
        let pad = if cfg.pad_code.trim().is_empty() {
            "local".to_string()
        } else {
            cfg.pad_code.trim().to_string()
        };
        cfg.accounts.push(crate::model::Account {
            skip: false,
            username: user.trim().to_string(),
            user_id: uid.trim().to_string(),
            package: pkg.trim().to_string(),
            server: String::new(),
            pad_code: pad,
        });
        true
    });
    match res {
        Ok((cfg, added)) => {
            let shared = shared_ref();
            {
                let mut s = crate::state::lock(&shared);
                crate::state::mirror_accounts(&mut s, &cfg.accounts);
                s.config = cfg;
            }
            if added {
                crate::state::log(&shared, crate::model::Level::Action, format!("account added: {user} ({pkg})"));
            }
            jstring_out(&mut env, "")
        }
        Err(e) => jstring_out(&mut env, &e),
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
    let out = launch_account(&name);
    jstring_out(&mut env, &out)
}

/// The Open button: Roblox itself, without joining the game. Monitoring leaves
/// the account alone until it is asked to join, or it would restart the client
/// into the game.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_openAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let out = open_account(&name);
    jstring_out(&mut env, &out)
}

/// In a process that was only just started, only the saved config knows them.
fn find_account(shared: &SharedRef, name: &str) -> Option<crate::model::Account> {
    let known = {
        let s = crate::state::lock(shared);
        s.accounts
            .iter()
            .map(|a| &a.account)
            .chain(&s.config.accounts)
            .find(|a| a.username.eq_ignore_ascii_case(name))
            .cloned()
    };
    known.or_else(|| Config::load().accounts.into_iter().find(|a| a.username.eq_ignore_ascii_case(name)))
}

/// The row of an account whose client is closed or opened by hand.
fn set_row(shared: &SharedRef, name: &str, status: crate::model::Status, detail: &str) {
    let mut s = crate::state::lock(shared);
    if let Some(rt) = s.accounts.iter_mut().find(|r| r.account.username.eq_ignore_ascii_case(name)) {
        // A stopped account is not looked after, so nothing may wait for monitoring.
        rt.status = if rt.account.skip && status == crate::model::Status::Offline { crate::model::Status::Idle } else { status };
        rt.detail = detail.into();
        rt.restarting = false;
        rt.disconnect_since = None;
        rt.backgrounded_since = None;
        rt.starting_since = None;
        rt.launching_since = None;
        rt.exec = None;
        rt.timer.clear();
    }
}

/// Saved, and known to monitoring if it runs.
fn set_watched(shared: &SharedRef, name: &str, on: bool) -> Result<Config, String> {
    let (cfg, ()) = Config::update(|c| c.watch(name, on))?;
    let mut s = crate::state::lock(shared);
    s.config = cfg.clone();
    for rt in s.accounts.iter_mut().filter(|rt| rt.account.username.eq_ignore_ascii_case(name)) {
        rt.account.skip = !on;
    }
    Ok(cfg)
}

/// Start or stop monitoring for one account. "" or an error; `!start` and
/// `!stop` ask the app to start or stop monitoring itself: nobody else is
/// monitored then.
fn watch_account(name: &str, on: bool) -> String {
    if STARTING.load(Ordering::SeqCst) {
        return "monitoring is just starting, try again in a moment".into();
    }
    let shared = shared_ref();
    let Some(account) = find_account(&shared, name) else {
        return "unknown account".into();
    };
    if on {
        if Config::load().effective_server(&account).is_empty() {
            return "set a place ID in Settings first".into();
        }
        if !engine_running() {
            return match Config::update(|c| c.watch_only(name)) {
                Ok((cfg, ())) => {
                    crate::state::lock(&shared).config = cfg;
                    "!start".into()
                }
                Err(e) => e,
            };
        }
        return rejoin_account(name);
    }
    if !engine_running() {
        return String::new();
    }
    if let Err(e) = set_watched(&shared, name, false) {
        return e;
    }
    let err = stop_account(name);
    if !err.is_empty() {
        // Its client is still open, so monitoring goes on.
        let _ = set_watched(&shared, name, true);
        set_row(&shared, name, crate::model::Status::Offline, "could not be closed");
        return err;
    }
    crate::state::log(&shared, crate::model::Level::Info, format!("{name} is no longer monitored"));
    // Read again: another account may have been started while this one closed.
    if Config::load().watches_nobody() { "!stop".into() } else { String::new() }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_watchAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
    on: jboolean,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let out = watch_account(&name, on != 0);
    jstring_out(&mut env, &out)
}

/// The key for saved cookies and the webhook URL, 32 bytes.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_unlock<'l>(env: JNIEnv<'l>, _class: JClass<'l>, key: jni::objects::JByteArray<'l>) -> jboolean {
    init_logging();
    let key: Option<crate::vault::Key> = env.convert_byte_array(&key).ok().and_then(|k| k.try_into().ok());
    let Some(key) = key else {
        return 0;
    };
    crate::vault::set_key(Some(key));
    crate::engine::seal_saved(&shared_ref());
    1
}

/// Forgets the key and everything that was encrypted with it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_dropSealed<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    crate::vault::set_key(None);
    let out = crate::engine::drop_sealed().err().unwrap_or_default();
    if out.is_empty() {
        crate::state::lock(&shared_ref()).config = Config::load();
    }
    jstring_out(&mut env, &out)
}

/// The next start takes every account again. Nothing while monitoring runs.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_watchAll<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let out = if engine_running() { String::new() } else { Config::update(Config::watch_all).err().unwrap_or_default() };
    jstring_out(&mut env, &out)
}

fn open_account(name: &str) -> String {
    let shared = shared_ref();
    let pkg = {
        let mut s = crate::state::lock(&shared);
        if let Some(rt) = s.accounts.iter_mut().find(|r| r.account.username.eq_ignore_ascii_case(name)) {
            if rt.restarting || rt.status == crate::model::Status::Launching {
                return "this client is being started, try again in a moment".into();
            }
            // Locked and banned accounts are left alone anyway, and keep saying so.
            if rt.status != crate::model::Status::Failed {
                rt.status = crate::model::Status::Idle;
                rt.detail = "opened by hand".into();
                rt.disconnect_since = None;
                rt.backgrounded_since = None;
                rt.starting_since = None;
                rt.launching_since = None;
                rt.exec = None;
                rt.timer.clear();
            }
            Some(rt.account.package_or_default().to_string())
        } else {
            None
        }
    };
    let pkg = pkg.or_else(|| {
        let cfg = Config::load();
        cfg.accounts.iter().find(|a| a.username.eq_ignore_ascii_case(name)).map(|a| a.package_or_default().to_string())
    });
    let Some(pkg) = pkg else {
        return "unknown account".into();
    };
    crate::state::set_opened(name, true);
    let script = crate::device::open_signed_out_script(&pkg);
    done(crate::device::run_client_action(&script), &format!("open {name} without joining"))
}

/// Start the client and join the game.
fn launch_account(name: &str) -> String {
    crate::state::set_opened(name, false);
    let shared = shared_ref();
    if engine_running() {
        let _ = set_watched(&shared, name, true);
    }
    let cfg = Config::load();
    let account = find_account(&shared, &name);
    let Some(account) = account else {
        return "unknown account".into();
    };
    let server = cfg.effective_server(&account);
    let pkg = account.package_or_default().to_string();
    let cmd = crate::device::launch_sequence(&pkg, &server);
    crate::state::log(&shared, crate::model::Level::Action, format!("manual launch {name}"));
    match crate::device::run_client_action(&cmd) {
        Ok(_) => {
            let mut s = crate::state::lock(&shared);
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
            String::new()
        }
        Err(e) => {
            crate::state::log(&shared, crate::model::Level::Error, format!("manual launch {name} failed: {e}"));
            e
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
    let out = stop_account(&name);
    jstring_out(&mut env, &out)
}

fn stop_account(name: &str) -> String {
    let shared = shared_ref();
    let account = find_account(&shared, &name);
    let Some(account) = account else {
        return "unknown account".into();
    };
    let pkg = account.package_or_default();
    let cmd = crate::device::kill_script(pkg);
    crate::state::log(&shared, crate::model::Level::Action, format!("manual stop {name}"));
    // Marked before the close, or monitoring sees a client that died and starts
    // it again. A start that is already running opens it, so that ends first.
    set_row(&shared, name, crate::model::Status::Idle, "stopped manually");
    crate::engine::wait_launches_done(LAUNCH_WAIT_MAX);
    let res = crate::device::run_client_action(&cmd);
    let gone = crate::device::run_on_this_device(&format!("pidof {pkg} 2>/dev/null"))
        .map(|o| o.trim().is_empty())
        .unwrap_or(false);
    let res = if res.is_err() && gone { Ok(String::new()) } else { res };
    match res {
        Ok(_) => String::new(),
        Err(e) => {
            // Still open: back to monitoring, which finds out how it is.
            set_row(&shared, name, crate::model::Status::Offline, "could not be closed");
            crate::state::log(&shared, crate::model::Level::Error, format!("manual stop {name} failed: {e}"));
            e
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
    let out = rejoin_account(&name);
    jstring_out(&mut env, &out)
}

fn rejoin_account(name: &str) -> String {
    crate::state::set_opened(name, false);
    let shared = shared_ref();
    // Whoever is joined while monitoring runs is monitored.
    if engine_running() {
        if let Err(e) = set_watched(&shared, name, true) {
            return e;
        }
    }
    let cfg = Config::load();
    // Engine running: use the real rejoin flow (bookkeeping, webhook, wait).
    let idx = {
        let s = crate::state::lock(&shared);
        s.accounts
            .iter()
            .position(|a| a.account.username.eq_ignore_ascii_case(name))
    };
    if let Some(idx) = idx {
        crate::engine::rejoin_now(cfg, shared.clone(), idx);
        return String::new();
    }
    // No engine: plain stop + launch.
    let account = find_account(&shared, name);
    let Some(account) = account else {
        return "unknown account".into();
    };
    let pkg = account.package_or_default().to_string();
    let cmd = crate::device::launch_sequence(&pkg, &cfg.effective_server(&account));
    crate::state::log(&shared, crate::model::Level::Action, format!("manual rejoin {name}"));
    crate::device::run_client_action(&cmd).err().unwrap_or_default()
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
    let shared = shared_ref();
    let account = find_account(&shared, &name);
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let pkg = account.package_or_default();
    let cmd = crate::device::kill_script(pkg);
    crate::state::log(&shared, crate::model::Level::Action, format!("manual kill {name}"));
    let restarting = |s: &crate::state::Shared| s.accounts.iter().any(|r| r.account.username.eq_ignore_ascii_case(&name) && r.restarting);
    let was_restarting = restarting(&crate::state::lock(&shared));
    let res = crate::device::run_client_action(&cmd);
    let gone = crate::device::run_on_this_device(&format!("pidof {pkg} 2>/dev/null"))
        .map(|o| o.trim().is_empty())
        .unwrap_or(false);
    if res.is_ok() || gone {
        let mut s = crate::state::lock(&shared);
        // Monitoring saw it close and is starting it already: leave that alone.
        let taken = !was_restarting && restarting(&s);
        if let Some(r) = s
            .accounts
            .iter_mut()
            .find(|r| !taken && r.account.username.eq_ignore_ascii_case(&name))
        {
            r.status = if r.account.skip { crate::model::Status::Idle } else { crate::model::Status::Offline };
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
            &shared,
            crate::model::Level::Error,
            format!("manual kill {name} failed: {e}"),
        );
        jstring_out(&mut env, &e)
    }
}

/// Longest wait for a launch script that is already running (it polls up to
/// `launch_wait_s`, 30 s by default).
const LAUNCH_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(60);

/// Pauses engine launches/restarts while a manual logout is in progress, and
/// first lets a launch that is already running finish.
fn pause_for_logout() -> crate::engine::LogoutPause {
    let pause = crate::engine::LogoutPause::begin();
    crate::engine::wait_launches_done(LAUNCH_WAIT_MAX);
    pause
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_loginCookie<'l>(mut env:JNIEnv<'l>,_:JClass<'l>,pkg:jni::objects::JString<'l>,cookie:jni::objects::JString<'l>)->jstring {
    let package=match package_arg(&mut env,&pkg) {Ok(p)=>p,Err(e)=>return jstring_out(&mut env,&e)};
    let supplied:String=env.get_string(&cookie).map(|s|s.into()).unwrap_or_default();
    let session=match crate::cookie_login::prepare(&supplied) {Ok(v)=>v,Err(e)=>return jstring_out(&mut env,&e)};
    let _pause=pause_for_logout();
    let result=(||->Result<(),String> {
        let p=env.new_string(&package).map_err(|_|"Login could not start")?;
        let c=env.new_string(&session.cookie).map_err(|_|"Login could not start")?;
        let value=env.call_static_method("com/monke/tool/CookieLogin","perform","(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",&[
            jni::objects::JValue::Object(p.as_ref()),jni::objects::JValue::Object(c.as_ref())])
            .map_err(|_|"Client login transaction failed")?.l().map_err(|_|"Client did not answer")?;
        let error:String=env.get_string(&jni::objects::JString::from(value)).map_err(|_|"Client did not answer")?.into();
        if !error.is_empty() {return Err(error)}
        let (cfg,removed)=Config::update(|cfg| {
            let removed:Vec<_>=cfg.accounts.iter().filter(|a|a.package_or_default()==package).map(|a|a.username.clone()).collect();
            cfg.accounts.retain(|a|a.package_or_default()!=package);
            removed
        }).map_err(|_|"Cookie saved, but Monke could not refresh account settings")?;
        for name in removed {crate::engine::replaced_login(&name);}
        let shared=shared_ref();
        {let mut s=crate::state::lock(&shared);crate::state::mirror_accounts(&mut s,&cfg.accounts);s.config=cfg;}
        crate::device::run_client_action(&crate::device::login_launch_script(&package)).map_err(|_|"Login saved; open the client to finish signing in")?;
        crate::state::log(&shared,crate::model::Level::Action,format!("cookie saved for {package}; client opened to authenticate"));
        Ok(())
    })();
    if env.exception_check().unwrap_or(false) {let _=env.exception_clear();}
    jstring_out(&mut env,&result.err().unwrap_or_default())
}

/// After a log out that failed: the accounts are still signed in. "Offline"
/// makes monitoring look at them again; a new row would be left alone.
fn put_back(shared: &SharedRef, accounts: &[crate::model::Account]) {
    if let Ok((restored, ())) = Config::update(|c| {
        for a in accounts {
            if !c.accounts.iter().any(|x| x.package == a.package) {
                c.accounts.push(a.clone());
            }
        }
    }) {
        let mut s = crate::state::lock(shared);
        crate::state::mirror_accounts(&mut s, &restored.accounts);
        s.config = restored;
    }
    for a in accounts {
        set_row(shared, &a.username, crate::model::Status::Offline, "log out failed");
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
    let shared = shared_ref();
    let account = find_account(&shared, &name);
    let Some(account) = account else {
        return jstring_out(&mut env, "unknown account");
    };
    let pkg = account.package_or_default().to_string();
    let _pause = pause_for_logout();

    // Remove from config/shared FIRST: the engine loop stops seeing this
    // account before the client is stopped and relaunched to the login page.
    let (next_cfg, removed) = match Config::update(|c| {
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut c.accounts)
            .into_iter()
            .partition(|a| {
                a.username.eq_ignore_ascii_case(&name) || a.package.eq_ignore_ascii_case(&pkg)
            });
        c.accounts = keep;
        gone
    }) {
        Ok(v) => v,
        Err(e) => return jstring_out(&mut env, &e),
    };
    {
        let mut s = crate::state::lock(&shared);
        s.config = next_cfg.clone();
        crate::state::mirror_accounts(&mut s, &next_cfg.accounts);
    }
    crate::state::log(
        &shared,
        crate::model::Level::Action,
        format!("manual logout {name} ({pkg})"),
    );
    let cmd = crate::device::logout_only_script(&pkg);
    if let Err(e) = crate::device::run_client_action(&cmd) {
        put_back(&shared, &removed);
        crate::state::log(
            &shared,
            crate::model::Level::Error,
            format!("manual logout {name} failed: {e}"),
        );
        return jstring_out(&mut env, &e);
    }
    crate::state::log(
        &shared,
        crate::model::Level::Action,
        format!("account logged out: {name} ({pkg})"),
    );
    crate::locks::forget_login(&name);
    let err = open_login_page(&shared, &pkg).err().unwrap_or_default();
    jstring_out(&mut env, &err)
}

/// The saved login cookie of one account, for the owner's dashboard. The caller
/// encrypts it before it leaves the app. Never log it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_accountCookie<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(|v| v.into()).unwrap_or_default();
    let cookie = crate::engine::archived_cookie(&name).unwrap_or_else(|| {
        let cfg = Config::load();
        cfg.accounts
            .iter()
            .find(|a| a.username.eq_ignore_ascii_case(&name))
            .map(|a| a.package_or_default().to_string())
            .and_then(|pkg| {
                crate::device::cookie_values(&cfg, &cfg.pad_code, std::slice::from_ref(&pkg)).remove(&pkg)
            })
            .unwrap_or_default()
    });
    jstring_out(&mut env, &cookie)
}

/// Log out every configured account/client, relaunch each to the login page,
/// and clear the configured account list before touching any client.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_logoutAllAccounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    init_logging();
    let shared = shared_ref();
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
    cancel_open_all();
    let _pause = pause_for_logout();
    let (next_cfg, removed) = match Config::update(|c| std::mem::take(&mut c.accounts)) {
        Ok(v) => v,
        Err(e) => return jstring_out(&mut env, &e),
    };
    {
        let mut s = crate::state::lock(&shared);
        s.config = next_cfg.clone();
        crate::state::mirror_accounts(&mut s, &next_cfg.accounts);
    }
    // Log every client out first, then open them: one that fails must not
    // keep the others signed in or closed.
    let mut errors: Vec<String> = Vec::new();
    let mut logged_out: Vec<&String> = Vec::new();
    for pkg in &pkgs {
        let cmd = crate::device::logout_only_script(pkg);
        match crate::device::run_client_action(&cmd) {
            Ok(_) => {
                crate::state::log(
                    &shared,
                    crate::model::Level::Action,
                    format!("logged out: {pkg}"),
                );
                for a in removed.iter().filter(|a| a.package_or_default().trim() == pkg) {
                    crate::locks::forget_login(&a.username);
                }
                logged_out.push(pkg);
            }
            Err(e) => {
                crate::state::log(
                    &shared,
                    crate::model::Level::Error,
                    format!("log out of {pkg} failed: {e}"),
                );
                let kept: Vec<_> = removed.iter().filter(|a| a.package_or_default().trim() == pkg).cloned().collect();
                put_back(&shared, &kept);
                errors.push(e);
            }
        }
    }
    for pkg in logged_out {
        if let Err(e) = open_login_page(&shared, pkg) {
            errors.push(e);
        }
    }
    jstring_out(&mut env, &errors.join("; "))
}

/// Open a logged-out client on Roblox's sign-up / log-in page.
fn open_login_page(shared: &SharedRef, pkg: &str) -> Result<(), String> {
    match crate::device::run_client_action(&crate::device::login_launch_script(pkg)) {
        Ok(_) => {
            crate::state::log(
                shared,
                crate::model::Level::Action,
                format!("{pkg} opened on the sign-up page"),
            );
            Ok(())
        }
        Err(e) => {
            crate::state::log(
                shared,
                crate::model::Level::Error,
                format!("opening {pkg} after log out failed: {e}"),
            );
            Err(format!("logged out, but {e}"))
        }
    }
}

/// Background account sync, called from the Kotlin polling coroutine (IO).
/// Returns "count|place" so the caller can log it cheaply.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_syncAccounts<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    let shared = shared_ref();
    sync_accounts(&shared);
    let s = crate::state::lock(&shared);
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
    let shared = shared_ref();
    let now = Config::load();
    let pad = if now.pad_code.trim().is_empty() { "local" } else { now.pad_code.trim() };
    // The next scan would add it again, and then nobody watches it.
    if crate::device::detect_accounts(&now, pad).is_ok_and(|found| found.iter().any(|d| d.username.eq_ignore_ascii_case(&name))) {
        return jstring_out(&mut env, "still signed in on its client, so it would come back. Use Log out.");
    }
    let cfg = match Config::update(|c| {
        let before = c.accounts.len();
        c.accounts.retain(|a| !a.username.eq_ignore_ascii_case(&name));
        c.accounts.len() != before
    }) {
        Ok((c, true)) => c,
        Ok((_, false)) => return jstring_out(&mut env, "unknown account"),
        Err(e) => return jstring_out(&mut env, &e),
    };
    {
        let mut s = crate::state::lock(&shared);
        s.config = cfg.clone();
        crate::state::mirror_accounts(&mut s, &cfg.accounts);
    }
    crate::state::log(
        &shared,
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

/// Clients without an account: package, state and "1" if it is outside its
/// own screen, separated by U+001F, joined by U+001E.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_otherClients<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    let cfg = Config::load();
    let rows: Vec<String> = crate::clients::overview(&cfg)
        .into_iter()
        .filter(|c| !cfg.accounts.iter().any(|a| a.package_or_default() == c.pkg))
        .map(|c| format!("{}\u{1f}{}\u{1f}{}", c.pkg, if c.open { "Signed out" } else { "Closed" }, u8::from(c.outside)))
        .collect();
    jstring_out(&mut env, &rows.join("\u{1e}"))
}

fn package_arg(env: &mut JNIEnv<'_>, pkg: &jni::objects::JString<'_>) -> Result<String, String> {
    let p: String = env.get_string(pkg).map(Into::into).unwrap_or_default();
    // The name ends up in a root shell script.
    if crate::clients::installed(&Config::load()).contains(&p) { Ok(p) } else { Err("this client is not on the phone".into()) }
}

fn done(res: Result<String, String>, what: &str) -> String {
    let shared = shared_ref();
    match res {
        Ok(out) => {
            crate::state::log(&shared, crate::model::Level::Action, what);
            if let Some(pkg) = crate::device::not_placed(&out) {
                crate::state::log(&shared, crate::model::Level::Warn, format!("{pkg} may not fill its screen: it did not close in time"));
            }
            String::new()
        }
        Err(e) => {
            crate::state::log(&shared, crate::model::Level::Error, format!("{what} failed: {e}"));
            e
        }
    }
}

fn open_signed_out(pkg: &str) -> String {
    let script = crate::device::open_signed_out_script(pkg);
    done(crate::device::run_client_action(&script), &format!("open {pkg} on the sign-in page"))
}

/// Open, or restart, a client nobody is signed in to.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_openClient<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    pkg: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let out = package_arg(&mut env, &pkg).map_or_else(|e| e, |p| open_signed_out(&p));
    jstring_out(&mut env, &out)
}

/// Close a client nobody is signed in to.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_closeClient<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    pkg: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let out = package_arg(&mut env, &pkg).map_or_else(
        |e| e,
        |p| {
            let script = crate::device::kill_script(&p);
            done(crate::device::run_client_action(&script), &format!("close {p}"))
        },
    );
    jstring_out(&mut env, &out)
}

/// Remove a client nobody is signed in to from the phone.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_uninstallClient<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    pkg: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let p = text_arg(&mut env, &pkg);
    let res = crate::clients::uninstall(&Config::load(), &p);
    let out = done(res.map(|()| String::new()), &format!("uninstall {p}"));
    jstring_out(&mut env, &out)
}

// ---- the Client Cloner (cloner.rs) -------------------------------------------

fn text_arg(env: &mut JNIEnv<'_>, s: &jni::objects::JString<'_>) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// APKs to clone from, newest first: kind, path, bytes, changed, version,
/// separated by U+001F, joined by U+001E; else "ERR " and the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_cloneSources<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let out = match crate::cloner::sources() {
        Ok(all) => all.iter().map(|s| s.row()).collect::<Vec<_>>().join("\u{1e}"),
        Err(e) => format!("ERR {e}"),
    };
    jstring_out(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_fetchApk<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    path: jni::objects::JString<'l>,
    to: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let (path, to) = (text_arg(&mut env, &path), text_arg(&mut env, &to));
    jstring_out(&mut env, &crate::cloner::fetch(&path, &to).err().unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_installClone<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    apk: jni::objects::JString<'l>,
    pkg: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let (apk, pkg) = (text_arg(&mut env, &apk), text_arg(&mut env, &pkg));
    let res = crate::cloner::install(&apk, &pkg);
    let out = done(res.map(|()| String::new()), &format!("install the clone {pkg}"));
    jstring_out(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_saveClone<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    apk: jni::objects::JString<'l>,
    name: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let (apk, name) = (text_arg(&mut env, &apk), text_arg(&mut env, &name));
    jstring_out(&mut env, &crate::cloner::save(&apk, &name).err().unwrap_or_default())
}

/// Copies a client's newest Roblox logs, without logins, into a folder of Monke.
/// How many, else "ERR " and the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_collectLogs<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    pkg: jni::objects::JString<'l>,
    dir: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let (pkg, dir) = (text_arg(&mut env, &pkg), text_arg(&mut env, &dir));
    let out = crate::robloxlogs::collect(&pkg, &dir).map_or_else(|e| format!("ERR {e}"), |n| n.to_string());
    jstring_out(&mut env, &out)
}

/// Deletes the Roblox logs of these clients, package names with spaces between.
/// How many, else "ERR " and the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_clearLogs<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    pkgs: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let pkgs = text_arg(&mut env, &pkgs);
    let list: Vec<&str> = pkgs.split_whitespace().collect();
    let out = crate::robloxlogs::clear(&list).map_or_else(|e| format!("ERR {e}"), |n| n.to_string());
    jstring_out(&mut env, &out)
}

/// Empties Activity, the page and the file. "" or the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_clearActivity<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    // The runtime opens the journal.
    let shared = shared_ref();
    let res = crate::journal::clear();
    if res.is_ok() {
        crate::state::lock(&shared).logs.clear();
    }
    jstring_out(&mut env, &res.err().unwrap_or_default())
}

/// Copies Activity of this and earlier processes to a file of Monke. "" or the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_saveActivity<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    to: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let to = text_arg(&mut env, &to);
    // The runtime opens the journal.
    drop(runtime());
    let res = crate::cloner::own_file(&to, "cache/").and_then(|()| crate::journal::save(std::path::Path::new(&to)));
    jstring_out(&mut env, &res.err().unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_saveLogs<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    zip: jni::objects::JString<'l>,
    name: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let (zip, name) = (text_arg(&mut env, &zip), text_arg(&mut env, &name));
    jstring_out(&mut env, &crate::robloxlogs::save(&zip, &name).err().unwrap_or_default())
}

/// The text of Download/clones.json, else "ERR " and the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_readCloneSet<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let out = crate::cloner::read_set().unwrap_or_else(|e| format!("ERR {e}"));
    jstring_out(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_saveCloneSet<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    file: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let file = text_arg(&mut env, &file);
    jstring_out(&mut env, &crate::cloner::save_set(&file).err().unwrap_or_default())
}

// ---- the clients' own screens (screens.rs) ----------------------------------

/// Starts the helper that owns the screens; it reports to Monke by broadcast.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_screenHelper<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    apk: jni::objects::JString<'l>,
    secret: jni::objects::JString<'l>,
    uid: jni::sys::jint,
    build: jni::sys::jint,
) -> jstring {
    init_logging();
    let apk: String = env.get_string(&apk).map(Into::into).unwrap_or_default();
    let secret: String = env.get_string(&secret).map(Into::into).unwrap_or_default();
    if !crate::device::have_root() {
        crate::device::reprobe_root();
    }
    let res = crate::screens::helper_script(&apk, &secret, uid, build).and_then(|s| crate::device::run_on_this_device(&s));
    jstring_out(&mut env, &res.err().unwrap_or_default())
}

/// What the helper wrote last, for when it does not answer.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_screenHelperWords<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    let out = crate::device::run_on_this_device_timeout(&crate::screens::last_words_script(), 10).unwrap_or_default();
    jstring_out(&mut env, out.trim())
}

/// See `screens::set`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_setScreens<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>, spec: jni::objects::JString<'l>) {
    let spec: String = env.get_string(&spec).map(Into::into).unwrap_or_default();
    crate::screens::set(&spec);
}

/// "width|height|density" of a client's screen.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_screenSize<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    let (w, h, dpi) = crate::screens::size(Config::load().client_height);
    jstring_out(&mut env, &format!("{w}|{h}|{dpi}"))
}

/// "package=kind,…" for every client on this phone, see [`crate::clients::Window`].
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_installedClients<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let list: Vec<String> = crate::clients::installed(&Config::load())
        .into_iter()
        .map(|p| format!("{p}={}", crate::clients::window_of(&p) as u8))
        .collect();
    jstring_out(&mut env, &list.join(","))
}

/// "package=l,t,r,b;…": where the clients' windows are on their screens.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_clientWindows<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let list: Vec<String> = crate::clients::windows(&Config::load()).into_iter().map(|(p, f)| format!("{p}={f}")).collect();
    jstring_out(&mut env, &list.join(";"))
}

/// A line in Activity from the Kotlin side.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_note<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>, text: jni::objects::JString<'l>, bad: jni::sys::jboolean) {
    let text: String = env.get_string(&text).map(Into::into).unwrap_or_default();
    let level = if bad != 0 { crate::model::Level::Error } else { crate::model::Level::Info };
    crate::state::log(&shared_ref(), level, text);
}

/// Send one status message to the Discord webhook right now. Empty string on
/// success, otherwise the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_testWebhook<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let cfg = Config::load();
    if cfg.webhook_url.trim().is_empty() {
        return env.new_string("Add a webhook URL first").unwrap().into_raw();
    }
    let shared = shared_ref();
    let embed = crate::engine::status_snapshot(&shared, Some("Test message"), Some("Monke Tool is connected."), None);
    let answer = match crate::apis::send(&crate::apis::agent(), &cfg.webhook_url, &embed, &[], None, None) {
        Ok(_) => {
            crate::state::log(&shared, crate::model::Level::Ok, "test webhook sent");
            String::new()
        }
        Err(e) => {
            crate::state::log(&shared, crate::model::Level::Error, format!("test webhook failed: {e}"));
            e
        }
    };
    env.new_string(answer).unwrap().into_raw()
}

/// Send `accounts.txt` to the Discord webhook right now. Empty string on success,
/// otherwise the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_sendAccountsFile<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let shared = shared_ref();
    sync_accounts(&shared);
    let answer = match crate::engine::send_accounts_now(&Config::load(), &shared) {
        Ok(()) => {
            crate::state::log(&shared, crate::model::Level::Ok, "accounts file sent");
            String::new()
        }
        Err(e) => {
            crate::state::log(&shared, crate::model::Level::Error, format!("accounts file not sent: {e}"));
            e
        }
    };
    jstring_out(&mut env, &answer)
}

/// Close every client. Accounts count as stopped by hand, so monitoring leaves
/// them closed.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_closeAllClients<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let cfg = Config::load();
    let shared = shared_ref();
    let pkgs = crate::clients::installed(&cfg);
    cancel_open_all();
    let _pause = pause_for_logout();
    for rt in &mut crate::state::lock(&shared).accounts {
        rt.status = crate::model::Status::Idle;
        rt.detail = "stopped manually".into();
        rt.restarting = false;
        rt.launching_since = None;
        rt.exec = None;
        rt.timer.clear();
    }
    let out = done(crate::device::close_clients(&cfg, &cfg.pad_code, &pkgs).map(|()| String::new()), "close all clients");
    jstring_out(&mut env, &out)
}

fn monitored(user: &str) -> bool {
    let shared = shared_ref();
    let s = crate::state::lock(&shared);
    s.running && s.accounts.iter().any(|rt| rt.account.username.eq_ignore_ascii_case(user) && rt.status != crate::model::Status::Idle)
}

/// Counts up to end a running "Open all": someone wants clients closed.
static OPEN_ALL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn cancel_open_all() -> u64 {
    OPEN_ALL.fetch_add(1, Ordering::SeqCst) + 1
}

/// Open every client that is closed, one after another; with `signed_out` only
/// the ones without an account.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_openAllClients<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>, signed_out: jni::sys::jboolean) -> jstring {
    init_logging();
    let cfg = Config::load();
    let mut errors = Vec::new();
    let run = cancel_open_all();
    let cancelled = || OPEN_ALL.load(Ordering::SeqCst) != run;
    let mut last: Option<std::time::Instant> = None;
    for pkg in crate::clients::installed(&cfg) {
        let account = cfg.accounts.iter().find(|a| a.package_or_default() == pkg);
        if signed_out != 0 && account.is_some() {
            continue;
        }
        let wanted = || {
            // Monitoring opens its own, unless they were stopped by hand.
            if account.is_some_and(|a| (cfg.check_locked && crate::locks::block(&a.username).is_some()) || monitored(&a.username)) {
                return false;
            }
            // Neither open nor removed meanwhile.
            crate::clients::overview(&cfg).iter().any(|c| c.pkg == pkg && !c.open)
        };
        if !wanted() {
            continue;
        }
        // Starting two at once is more than these phones manage.
        if let Some(at) = last {
            while at.elapsed() < std::time::Duration::from_secs(8) && !cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            // Someone may have opened it by hand meanwhile.
            if !cancelled() && !wanted() {
                continue;
            }
        }
        if cancelled() {
            break;
        }
        last = Some(std::time::Instant::now());
        let err = match account {
            Some(a) => open_account(&a.username),
            None => open_signed_out(&pkg),
        };
        if !err.is_empty() {
            errors.push(err);
        }
    }
    jstring_out(&mut env, &errors.join("; "))
}

/// Ask Roblox about one account now; "" when it answered.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_checkAccount<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(Into::into).unwrap_or_default();
    let out = crate::locks::recheck(&shared_ref(), &name);
    jstring_out(&mut env, &out)
}

/// A random avatar, or the old one `back`, for one account or, with an empty
/// name, for all. "" when all went well.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_changeAvatar<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    user: jni::objects::JString<'l>,
    back: jni::sys::jboolean,
) -> jstring {
    init_logging();
    let name: String = env.get_string(&user).map(Into::into).unwrap_or_default();
    let out = crate::avatar::change(&shared_ref(), &name, back != 0);
    jstring_out(&mut env, &out)
}

/// Every published version as a JSON array, newest first, else "ERR " and the
/// reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_versions<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jstring {
    init_logging();
    let out = match crate::update::versions() {
        Ok(all) => serde_json::to_string(&all).unwrap_or_default(),
        Err(e) => format!("ERR {e}"),
    };
    jstring_out(&mut env, &out)
}

/// Download and install the version with this code into `dir`; "" or the reason.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_installVersion<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    code: jni::sys::jint,
    dir: jni::objects::JString<'l>,
) -> jstring {
    init_logging();
    let dir: String = env.get_string(&dir).map(Into::into).unwrap_or_default();
    let out = crate::update::install(code.max(0) as u32, std::path::Path::new(&dir));
    jstring_out(&mut env, &out.err().unwrap_or_default())
}

/// Percent downloaded, 100 while installing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_monke_tool_Native_updateProgress<'l>(
    _env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jni::sys::jint {
    crate::update::progress() as jni::sys::jint
}
