//! Device backend: executes shell scripts on the Android phone.
//!
//! Two transports, both driving the same shell commands:
//! - `VsCloud`  -> `vs.exe api async-cmd` (VSPhone cloud phone, runs as root)
//! - `LocalAdb` -> `adb -s <serial> shell`
//!
//! On-device mode runs scripts through the device's own root shell (`LocalShell`),
//! while `VsCloud`/`LocalAdb` drive remote phones from the desktop engine.

use crate::model::{Config, DeviceMode};
use crate::state::{DeviceRow, Telemetry};
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg_attr(not(windows), allow(unused_mut))]
fn hidden(mut cmd: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Partial wake lock so Android does not suspend the engine thread while the
/// app is backgrounded or the screen is off. Android only; no-op elsewhere.
pub mod wake_lock {
    /// Keep the activity pointer for later wake lock calls (Android only).
    #[cfg(target_os = "android")]
    pub fn init(app: &winit::platform::android::activity::AndroidApp) {
        imp::init(app);
    }

    pub fn hold(on: bool) {
        #[cfg(target_os = "android")]
        imp::hold(on);
        #[cfg(not(target_os = "android"))]
        let _ = on;
    }

    #[cfg(target_os = "android")]
    mod imp {
        use std::sync::OnceLock;

        use jni::objects::{GlobalRef, JObject, JValue};
        use jni::sys::{jobject, JavaVM as RawVm};
        use jni::{JNIEnv, JavaVM};

        struct Bridge {
            vm: JavaVM,
            activity: jobject,
        }

        // Both handles come from winit and stay valid for the app's lifetime.
        unsafe impl Send for Bridge {}
        unsafe impl Sync for Bridge {}

        static BRIDGE: OnceLock<Bridge> = OnceLock::new();
        static LOCK: std::sync::Mutex<Option<GlobalRef>> = std::sync::Mutex::new(None);

        pub fn init(app: &winit::platform::android::activity::AndroidApp) {
            let raw = app.vm_as_ptr() as *mut RawVm;
            let Ok(vm) = (unsafe { JavaVM::from_raw(raw) }) else {
                return;
            };
            let _ = BRIDGE.set(Bridge {
                vm,
                activity: app.activity_as_ptr() as jobject,
            });
        }

        fn context(env: &mut JNIEnv, bridge: &Bridge) -> Option<JObject<'static>> {
            let activity = unsafe { JObject::from_raw(bridge.activity) };
            let ctx = env
                .call_method(
                    activity,
                    "getApplicationContext",
                    "()Landroid/content/Context;",
                    &[],
                )
                .ok()?
                .l()
                .ok()?;
            Some(unsafe { JObject::from_raw(ctx.into_raw()) })
        }

        /// `PowerManager.PARTIAL_WAKE_LOCK` keeps the CPU alive without the
        /// screen; acquired with a long timeout so a crash cannot pin it on.
        pub fn hold(on: bool) {
            let Some(bridge) = BRIDGE.get() else {
                return;
            };
            let Ok(mut env) = bridge.vm.attach_current_thread() else {
                return;
            };
            let mut slot = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if on {
                if slot.is_some() {
                    return;
                }
                let res = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
                    let Some(ctx) = context(env, bridge) else {
                        return Ok(());
                    };
                    let name = env.new_string("power")?;
                    let pm = env
                        .call_method(
                            &ctx,
                            "getSystemService",
                            "(Ljava/lang/String;)Ljava/lang/Object;",
                            &[JValue::Object(&JObject::from(name))],
                        )?
                        .l()?;
                    let tag = env.new_string("monke:engine")?;
                    let lock = env
                        .call_method(
                            &pm,
                            "newWakeLock",
                            "(ILjava/lang/String;)Landroid/os/PowerManager$WakeLock;",
                            &[JValue::Int(1), JValue::Object(&JObject::from(tag))],
                        )?
                        .l()?;
                    env.call_method(
                        &lock,
                        "setReferenceCounted",
                        "(Z)V",
                        &[JValue::Bool(0)],
                    )?;
                    env.call_method(
                        &lock,
                        "acquire",
                        "(J)V",
                        &[JValue::Long(6 * 60 * 60 * 1000)],
                    )?;
                    *slot = Some(env.new_global_ref(&lock)?);
                    Ok(())
                });
                match res {
                    Ok(()) if slot.is_some() => log::info!("wake lock acquired"),
                    Ok(()) => log::warn!("wake lock: no android context"),
                    Err(e) => log::warn!("wake lock failed: {e:?}"),
                }
            } else if let Some(global) = slot.take() {
                let _ = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
                    env.call_method(&global, "release", "()V", &[])?;
                    Ok(())
                });
            }
        }
    }
}

/// Run a shell script on the target device and return its combined output.
pub fn run_script(cfg: &Config, pad_code: &str, script: &str) -> Result<String, String> {
    match cfg.device_mode {
        DeviceMode::VsCloud => run_vs(cfg, pad_code, script),
        DeviceMode::LocalAdb => run_adb(cfg, script),
        DeviceMode::LocalShell => run_local(script),
    }
}

/* --------------------------- local root shell -------------------------- */

/// Root-shell candidates, probed in order. Cloud phones often ship `vu`
/// instead of `su`, and a normal phone has `su` from Magisk/KernelSU.
/// Words after the first are arguments: AOSP's own `su` has no `-c` and wants
/// the user and the program instead.
const ROOT_CANDIDATES: [&str; 8] = [
    "/system/bin/vu",
    "su",
    "/system/bin/su",
    "/system/xbin/su",
    "/sbin/su",
    "/mnt/.xu/su",
    "su 0 sh",
    "/system/xbin/su 0 sh",
];

/// The command line that runs `script` in `shell`, a [`ROOT_CANDIDATES`] entry.
pub fn shell_argv<'a>(shell: &'a str, script: &'a str) -> Vec<&'a str> {
    shell.split(' ').chain(["-c", script]).collect()
}

pub fn shell_command(shell: &str, script: &str) -> Command {
    let argv = shell_argv(shell, script);
    let mut c = Command::new(argv[0]);
    c.args(&argv[1..]);
    c
}

static ROOT_SHELL: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What the root probe found, including why each candidate failed. The UI needs
/// the reason: "no root" looks identical to "root denied" from the outside.
#[derive(Clone, Debug, Default)]
pub struct RootReport {
    /// `Some(shell)` when a candidate returned uid=0.
    pub shell: Option<String>,
    /// `(candidate, reason)` for every candidate that failed.
    pub failures: Vec<(String, String)>,
}

impl RootReport {
    pub fn ok(&self) -> bool {
        self.shell.is_some()
    }

    /// One-line status for the UI.
    pub fn summary(&self) -> String {
        match &self.shell {
            Some(s) => format!("root via {s}"),
            None => {
                // Most candidates simply don't exist on a given phone. What
                // the one that does exist said is the useful part.
                let real = self.failures.iter().find(|(_, why)| !why.contains("No such file"));
                match real {
                    Some((cand, why)) => format!("no root ({cand}: {why})"),
                    None => "no root (this phone has no su program Monke can use)".to_string(),
                }
            }
        }
    }
}

static ROOT_REPORT: std::sync::OnceLock<std::sync::Mutex<RootReport>> =
    std::sync::OnceLock::new();

fn root_report_cell() -> &'static std::sync::Mutex<RootReport> {
    ROOT_REPORT.get_or_init(|| std::sync::Mutex::new(run_probe()))
}

/// Probe every candidate once and cache the outcome.
pub fn probe_root() -> RootReport {
    root_report_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Probe again, ignoring the cache — used by the "check again" button after the
/// user grants root. The fresh result (ok or not) replaces the cached one.
pub fn reprobe_root() -> RootReport {
    let fresh = run_probe();
    *root_report_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = fresh.clone();
    fresh
}

fn run_probe() -> RootReport {
    {
        let mut report = RootReport::default();
        for cand in ROOT_CANDIDATES {
            let out = shell_command(cand, "id").output();
            match out {
                Ok(o) if o.status.success()
                    && String::from_utf8_lossy(&o.stdout).contains("uid=0") =>
                {
                    let _ = ROOT_SHELL.set(cand.to_string());
                    report.shell = Some(cand.to_string());
                    return report;
                }
                Ok(o) => {
                    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    let why = if err.is_empty() {
                        format!("exit {}", o.status.code().unwrap_or(-1))
                    } else {
                        truncate(&err, 60)
                    };
                    report.failures.push((cand.to_string(), why));
                }
                Err(e) => report
                    .failures
                    .push((cand.to_string(), truncate(&e.to_string(), 60))),
            }
        }
        report
    }
}

/// Resolve the first candidate that yields `uid=0`.
/// Falls back to plain `sh` so unprivileged commands still run and surface
/// their own errors.
fn root_shell() -> &'static str {
    if let Some(shell) = ROOT_SHELL.get() {
        return shell.as_str();
    }
    let _ = probe_root();
    ROOT_SHELL.get().map(|s| s.as_str()).unwrap_or("sh")
}

/// The resolved root shell, for display in the UI/logs.
pub fn root_shell_name() -> &'static str {
    root_shell()
}

/// True when the app can actually run privileged commands on this device.
pub fn have_root() -> bool {
    probe_root().ok()
}

/// Execute `script` through the device's own root shell.
/// The script is passed as a single argv, so no extra quoting is needed.
/// Exempt this package from Doze/battery optimisation so the engine is not
/// frozen or killed while another app (Roblox) owns the screen. Silent when the
/// app already holds the exemption; best effort, failures are ignored.
pub fn ensure_unrestricted() {
    #[cfg(target_os = "android")]
    {
        let pkg = "com.monke.tool";
        let _ = run_local(&format!("cmd deviceidle whitelist +{pkg} >/dev/null 2>&1"));
        let _ = run_local(&format!(
            "cmd appops set {pkg} RUN_IN_BACKGROUND allow >/dev/null 2>&1;              cmd appops set {pkg} RUN_ANY_IN_BACKGROUND allow >/dev/null 2>&1"
        ));
    }
}

/// Run a shell command on this very phone (root), regardless of transport.
/// Used by the manual account buttons, which never target a cloud device.
pub fn run_on_this_device(script: &str) -> Result<String, String> {
    run_local_timeout(script, 120)
}

/// Held while a script opens or closes clients: two at once undo each other.
pub fn client_turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// For the engine, which holds the turn itself: like [`run_client_action`].
pub fn run_client_script(cfg: &Config, pad_code: &str, script: &str) -> Result<String, String> {
    let out = run_script(cfg, pad_code, script);
    CLIENT_CHANGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let out = out?;
    script_failure(&out).map_or(Ok(out), Err)
}

/// The client in `out` that opened where it was before, if any.
pub fn not_placed(out: &str) -> Option<&str> {
    out.lines().find_map(|l| l.trim().strip_prefix("NOT_PLACED "))
}

static CLIENT_CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Goes up whenever a client was opened or closed on request, so nobody shows
/// what was read before.
pub fn client_changes() -> u64 {
    CLIENT_CHANGES.load(std::sync::atomic::Ordering::SeqCst)
}

/// Like [`run_on_this_device`], but a script that reports it could not do its
/// job is an error. The plain runner returns any output as a success.
pub fn run_client_action(script: &str) -> Result<String, String> {
    run_client_action_timeout(script, 120)
}

pub fn run_client_action_timeout(script: &str, timeout_secs: u64) -> Result<String, String> {
    let turn = client_turn();
    let out = run_on_this_device_timeout(script, timeout_secs);
    drop(turn);
    CLIENT_CHANGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let out = out?;
    match script_failure(&out) {
        Some(why) => Err(why),
        None => Ok(out),
    }
}

/// The failure a client script printed, in words for the UI.
fn script_failure(out: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let (mark, pkg) = line.trim().split_once(' ')?;
        match mark {
            "ALIVE" => Some(format!("{pkg} is still running")),
            "LOGIN_KEPT" => Some(format!("the saved login of {pkg} could not be removed")),
            "SIGNED_IN" => Some(format!("someone is signed in to {pkg}. Wait until the account shows here, then log out first")),
            "OPEN_FAILED" => Some(format!("{pkg} did not open")),
            "BAD_TARGET" => Some(format!("{pkg} has no valid place or link")),
            _ => None,
        }
    })
}

/// Close every given client and make sure none is left.
pub fn close_clients(cfg: &Config, pad_code: &str, packages: &[String]) -> Result<(), String> {
    let script = close_clients_script(packages);
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(700));
        }
        let turn = client_turn();
        let out = run_script(cfg, pad_code, &script);
        drop(turn);
        CLIENT_CHANGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match out {
            Ok(out) => match script_failure(&out) {
                None if out.lines().any(|l| l.trim() == "CLOSED") => return Ok(()),
                None => last = "the phone did not confirm the close".into(),
                Some(why) => last = why,
            },
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn close_clients_script(packages: &[String]) -> String {
    format!(
        r#"{}; {}; for p in {}; do [ -n "$(pidof $p)" ] && echo "ALIVE $p"; done; echo CLOSED"#,
        kill_all_script(packages),
        wait_pids_gone_script(packages),
        packages.join(" ")
    )
}

pub fn run_on_this_device_timeout(script: &str, timeout_secs: u64) -> Result<String, String> {
    run_local_timeout(script, timeout_secs)
}

fn run_local(script: &str) -> Result<String, String> {
    run_local_timeout(script, 120)
}

fn run_local_timeout(script: &str, timeout_secs: u64) -> Result<String, String> {
    let primary = root_shell();
    // Root shells only (su / vu / etc): falling back to plain `sh` would run
    // privileged commands unprivileged and fail silently.
    let mut candidates: Vec<&str> = vec![primary];
    for c in ROOT_CANDIDATES {
        if !candidates.contains(&c) {
            candidates.push(c);
        }
    }
    let mut errors: Vec<String> = Vec::new();
    for shell in candidates {
        let mut child = match shell_command(shell, script)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                errors.push(format!("spawn {shell}: {e}"));
                continue;
            }
        };
        let mut out_pipe = child.stdout.take();
        let mut err_pipe = child.stderr.take();
        let out_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = out_pipe.as_mut() { let _ = p.read_to_end(&mut buf); }
            buf
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = err_pipe.as_mut() { let _ = p.read_to_end(&mut buf); }
            buf
        });
        // Hard timeout: a wedged root shell (e.g. a busy `dumpsys`/`am` call
        // on an overloaded device) must never hang the JNI thread or starve the
        // command channel.
        let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(2));
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        timed_out = true;
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    let _ = child.kill();
                    break None;
                }
            }
        };
        let out = out_thread.join().unwrap_or_default();
        let err = err_thread.join().unwrap_or_default();
        if timed_out {
            errors.push(format!("{shell}: timeout"));
            continue;
        }
        let ok = status.map(|s| s.success()).unwrap_or(false);
        let text = String::from_utf8_lossy(&out).to_string();
        let err = String::from_utf8_lossy(&err).to_string();
        if ok || !text.trim().is_empty() {
            return Ok(text);
        }
        // Root shells on these phones can fail sporadically (exit 1, no
        // stderr); fall through to the next candidate instead of giving up.
        let why = if err.trim().is_empty() {
            format!("exit {}", status.and_then(|s| s.code()).unwrap_or(-1))
        } else {
            truncate(err.trim(), 100)
        };
        errors.push(format!("{shell}: {why}"));
    }
    Err(errors.join(" | "))
}

fn run_vs(cfg: &Config, pad_code: &str, script: &str) -> Result<String, String> {
    if pad_code.trim().is_empty() {
        return Err("no device (padCode) selected".into());
    }
    let exe = cfg.vs_exe_path();
    if !exe.is_file() {
        return Err(format!("vs.exe not found at {}", exe.display()));
    }
    let params = serde_json::json!({
        "padCodes": [pad_code.trim()],
        "scriptContent": script,
    })
    .to_string();

    let out = hidden(Command::new(&exe))
        .args([
            "api", "async-cmd", "--yes", "--wait", "--timeout", "150s", "--json", "--params",
        ])
        .arg(&params)
        .output()
        .map_err(|e| format!("spawn vs.exe: {e}"))?;

    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| {
            let err = String::from_utf8_lossy(&out.stderr);
            format!("bad vs response: {}", truncate(err.trim(), 160))
        })?;

    if let Some(err) = value.get("error") {
        return Err(format!(
            "vs error: {}",
            err.get("message").and_then(|m| m.as_str()).unwrap_or("unknown")
        ));
    }

    let result = value
        .get("data")
        .and_then(|d| d.get(0))
        .and_then(|d| d.get("taskResult"))
        .and_then(|t| t.as_str())
        .unwrap_or("");

    Ok(result.to_string())
}

fn run_adb(cfg: &Config, script: &str) -> Result<String, String> {
    let mut cmd = Command::new("adb");
    if !cfg.adb_serial.trim().is_empty() {
        cmd.args(["-s", cfg.adb_serial.trim()]);
    }
    cmd.args(["shell", script]);
    let out = hidden(cmd)
        .output()
        .map_err(|e| format!("spawn adb: {e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("adb failed: {}", truncate(err.trim(), 160)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Read the device list from the VS CLI so the UI can offer a picker.
/// `LocalShell` has exactly one device — this phone — reported as `local`.
pub fn list_devices(cfg: &Config) -> Result<Vec<DeviceRow>, String> {
    match cfg.device_mode {
        DeviceMode::VsCloud => list_vs_devices(cfg),
        DeviceMode::LocalShell => Ok(vec![local_device_row(cfg)]),
        DeviceMode::LocalAdb => Ok(Vec::new()),
    }
}

fn local_device_row(cfg: &Config) -> DeviceRow {
    let mut row = DeviceRow {
        pad_code: "local".to_string(),
        name: "This device".to_string(),
        status: format!("root: {}", root_shell_name()),
        model: String::new(),
        android: String::new(),
    };
    if let Ok(out) = run_script(
        cfg,
        "local",
        "echo MODEL $(getprop ro.product.model); echo ANDROID $(getprop ro.build.version.release)",
    ) {
        for line in out.lines() {
            if let Some(v) = line.strip_prefix("MODEL ") {
                let v = v.trim();
                if !v.is_empty() {
                    row.model = v.to_string();
                    row.name = v.to_string();
                }
            } else if let Some(v) = line.strip_prefix("ANDROID ") {
                row.android = v.trim().to_string();
            }
        }
    }
    row
}

fn list_vs_devices(cfg: &Config) -> Result<Vec<DeviceRow>, String> {
    let exe = cfg.vs_exe_path();
    if !exe.is_file() {
        return Err(format!("vs.exe not found at {}", exe.display()));
    }
    let out = hidden(Command::new(&exe))
        .args(["device", "list", "--json"])
        .output()
        .map_err(|e| format!("spawn vs.exe: {e}"))?;

    let value: Value = serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
        .map_err(|_| "could not parse device list".to_string())?;

    let mut rows = Vec::new();
    if let Some(items) = value.get("data").and_then(|d| d.as_array()) {
        for item in items {
            let status_code = item.get("status").and_then(|s| s.as_i64()).unwrap_or(0);
            rows.push(DeviceRow {
                pad_code: str_of(item, "padCode"),
                name: str_of(item, "padName"),
                status: match status_code {
                    1 => "Running".to_string(),
                    0 => "Stopped".to_string(),
                    other => format!("State {other}"),
                },
                model: str_of(item, "goodName"),
                android: str_of(item, "androidVersion"),
            });
        }
    }
    if rows.is_empty() {
        return Err("account has no devices".into());
    }
    Ok(rows)
}

/// A Roblox client found on the device plus the account signed into it.
///
/// The account identity lives in the client's `appStorage.json`
/// (`Username` / `UserId`).
#[derive(Clone, Debug, Default)]
pub struct DetectedApp {
    pub package: String,
    pub path: String,
    pub username: String,
    pub user_id: String,
    /// Which phone this client lives on.
    pub pad_code: String,
}

impl DetectedApp {
    pub fn signed_in(&self) -> bool {
        !self.user_id.trim().is_empty() && self.user_id.trim() != "-1"
    }
}

/// Scan every installed Roblox client for its signed-in account.
///
/// The cloud-phone root shim truncates large stdout and the transport returns
/// shell output inside a JSON string, so binary chunking would corrupt a
/// multi-byte character split across chunks. Instead the device itself extracts
/// only the two fields we need — same result, no large payload.
/// `appStorage.json` is one long single-line object, and the transport clips
/// output at ~2 000 chars, so neither `cat` nor a whole-file grep is usable.
/// Splitting on commas and matching the key at the start of each fragment gives
/// us the two fields without moving the file. Note `UserId` is stored as a
/// *quoted string* (e.g. `"UserId":"12189323555"`), which is why a numeric
/// pattern finds nothing.
const STORAGE_SCAN: &str = r#"for f in /data/data/*/files/appData/LocalStorage/appStorage.json /data/user/[1-9]*/*/files/appData/LocalStorage/appStorage.json; do [ -f "$f" ] || continue; u=$(tr , "\n" < "$f" | grep -E '"Username"[[:space:]]*:' | head -n1 | cut -d: -f2- | tr -d '"'); i=$(tr , "\n" < "$f" | grep -E '"UserId"[[:space:]]*:' | head -n1 | cut -d: -f2- | tr -d '"'); echo "APP|$f|$u|$i"; done"#;

/// What a client is doing right now, judged from its Roblox logcat stream.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClientState {
    /// No process, or no activity record for the package.
    Dead,
    /// Running, but not in a game (home menu, kicked, torn down).
    Disconnected,
    /// Confirmed in a game: join line seen, ready marker after it.
    InGame,
    /// Teleport handshake open, waiting for the new server's ready marker.
    Teleporting,
    /// App sent to the background (`endGameInBackground`): not a drop.
    Backgrounded,
    /// Alive and logging, no usable join marker yet (fresh launch).
    Starting,
    /// Logged an experience ban: stop restarting this account.
    Banned,
}

/// Per-client probe: state plus the markers that identify the session.
#[derive(Clone, Debug)]
pub struct ClientProbe {
    pub state: ClientState,
    pub place_id: String,
    pub session_id: String,
    pub pid: u32,
    pub join_epoch: f64,
    pub ready_epoch: f64,
    pub last_disconnect_epoch: f64,
    pub disconnect_code: Option<u32>,
    pub activity: String,
    pub banned: bool,
}

impl ClientProbe {
    /// State to adopt this running client in after an engine restart, or
    /// `None` when it has to be relaunched.
    ///
    /// logcat only holds a client's last few minutes. When its start cuts
    /// through a teleport, what is left is the old server's teardown without
    /// the teleport that explains it, which folds to Disconnected while the
    /// client is playing. So Disconnected needs proof: an explicit disconnect
    /// line, or a session seen from its ready marker to its end. A client that
    /// is wrongly adopted is still caught by the executor watch.
    pub fn adopt_as(&self) -> Option<ClientState> {
        match self.state {
            ClientState::Dead | ClientState::Banned => None,
            ClientState::Disconnected
                if self.last_disconnect_epoch > 0.0 || self.ready_epoch > 0.0 =>
            {
                None
            }
            ClientState::Disconnected => Some(ClientState::InGame),
            live => Some(live),
        }
    }
}

impl Default for ClientProbe {
    fn default() -> Self {
        Self {
            state: ClientState::Dead,
            place_id: "0".into(),
            session_id: String::new(),
            pid: 0,
            join_epoch: 0.0,
            ready_epoch: 0.0,
            last_disconnect_epoch: 0.0,
            disconnect_code: None,
            activity: String::new(),
            banned: false,
        }
    }
}

/// Log predicates worth waking the engine for (POSIX ERE for awk).
pub(crate) const LOG_MARKERS: &str = concat!(
    r"! Joining game|setStage: \(stage:|Server RobloxGitHash|doTeleport: url",
    r"|finishTeleportWithJoinScriptPayload|Teleported\.|Teleporting to",
    r"|teleportPlaceId|Client:Disconnect|Destroying MegaReplicator",
    r"|Time to disconnect replication data|disconnect with reason",
    r"|Error Code:|Kicked|Lost connection|Connection lost|Disconnected from",
    r"|Disconnection Notification|[Bb]anned|Detected application backgrounding",
    r"|nativeAppBridgeV2LeaveGame|endGameInBackground",
    r"|raiseTeleportInitFailedEvent|Teleport failed|Teleport init failed",
    r"|Connection accepted from|Assigned peer id|onnection attempt failed|Handshake complete|Failed to connect to server|FSM: Error Occurred",
);

/// How much of a log line the probe sends, and how much for one client.
pub(crate) const LINE_CHARS: usize = 130;
pub(crate) const CLIENT_CHARS: usize = 1120;

/// One shell round trip: pid + activity record, then Roblox logcat lines that
/// match a marker. `incremental` reads only lines after the per-package cursor
/// (the engine's poll loop); otherwise the newest markers in the buffer are
/// returned (one-off UI queries). `cold` packages have no session view in
/// this engine process yet (fresh start, process restart, APK update): their
/// cursor file is ignored and the scan starts at the client's process start,
/// so a client that joined before this engine existed is still seen in game.
/// A client whose lines no longer fit is left out of this answer, with its
/// cursor where it was, so the next poll gets them.
/// Output is capped well under the transport's 2000-char limit; never echoes
/// a marker word (the shell's own stdout lands in logcat under another tag).
fn probe_script(pkgs: &[&str], cold: &[&str], incremental: bool) -> String {
    let mut script = format!("COLD=\" {} \"; SUM=0; ", cold.join(" "));
    // `-t <time>` starts at the last line read instead of sending the whole log.
    script.push_str("R() { logcat \"$@\" -v epoch -s Roblox --pid=$pid 2>/dev/null; }; ");
    script.push_str(
        "if [ ! -s /data/local/tmp/.monke_act ] || [ $(( $(date +%s) - $(stat -c %Y /data/local/tmp/.monke_act 2>/dev/null || echo 0) )) -gt 2 ]; then if mkdir /data/local/tmp/.monke_act.lock 2>/dev/null; then T=/data/local/tmp/.monke_act.$$; dumpsys activity activities > $T 2>/dev/null && mv $T /data/local/tmp/.monke_act; rmdir /data/local/tmp/.monke_act.lock 2>/dev/null; else sleep 1; fi; fi; for p in ",
    );
    script.push_str(&pkgs.join(" "));
    script.push_str(
        r#"; do pid=$(pidof $p | head -1); if [ -z "$pid" ]; then echo "STATE|$p|dead"; continue; fi; grep -q "$p/" /data/local/tmp/.monke_act 2>/dev/null || { echo "STATE|$p|dead"; continue; }; A=$(grep -oE "u0 $p/[A-Za-z0-9_.]+" /data/local/tmp/.monke_act | head -1 | cut -d' ' -f2); N=""; "#,
    );
    if incremental {
        script.push_str(
            r#"C=/data/local/tmp/monke_lc_$p; W=/data/local/tmp/monke_lc_new_$p; CP=$(cut -d' ' -f1 $C 2>/dev/null); CE=$(cut -d' ' -f2 $C 2>/dev/null); case "$COLD" in *" $p "*) CP="";; esac; if [ "$CP" != "$pid" ]; then N=1; CE=$(stat -c %Y /proc/$pid 2>/dev/null); fi; O=$(case "$CE" in (*.*) R -t "$CE" || R -d;; (*) R -d;; esac | awk -v c="$CE" -v w="$W" -v p="$p" '$1+0>c { t=$1; last=t; sub(/^[ 	]*[0-9.]+ +[0-9]+ +[0-9]+ +[A-Z] +[A-Za-z0-9_.]+ *: ?/, ""); if ($0 !~ /Log::Creator/ && $0 ~ /"#,
        );
    } else {
        script.push_str(
            r#"O=$(R -d | awk -v p="$p" '{ t=$1; sub(/^[ 	]*[0-9.]+ +[0-9]+ +[0-9]+ +[A-Z] +[A-Za-z0-9_.]+ *: ?/, ""); if ($0 !~ /Log::Creator/ && $0 ~ /"#,
        );
    }
    script.push_str(LOG_MARKERS);
    // Without thread and level, and the newest lines that fit: a teleport on a slow
    // phone writes a dozen of them between two polls.
    script.push_str(&format!(
        r#"/) {{ sub(/^[^,]*/, ""); sub(/,[0-9a-f]+,[0-9]+(,[A-Za-z]+)? \[/, ", ["); l[++n] = "EV|" p "|" t "|" substr($0,1,{LINE_CHARS}) }} }} END {{ {}for (i = n; i > 0 && (s += length(l[i]) + 1) <= {CLIENT_CHARS}; i--); while (++i <= n) print l[i] }}'); "#,
        if incremental { r#"if (last != "") print last > w; "# } else { "" }
    ));
    script.push_str(r#"if [ $SUM -gt 0 ] && [ $((SUM+${#O})) -gt 1150 ]; then rm -f $W; continue; fi; SUM=$((SUM+${#O})); echo "STATE|$p|ok"; echo "ACT|$p|$A"; [ -n "$N" ] && echo "NEW|$p"; [ -n "$O" ] && echo "$O"; "#);
    if incremental {
        script.push_str(r#"[ -s $W ] && echo "$pid $(cat $W)" > $C && rm -f $W; "#);
    }
    script.push_str("done | head -c 1750");
    script
}

pub(crate) fn now_epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn state_of(state: crate::logscan::LogState) -> ClientState {
    use crate::logscan::LogState;
    match state {
        LogState::Starting => ClientState::Starting,
        LogState::InGame => ClientState::InGame,
        LogState::Teleporting => ClientState::Teleporting,
        LogState::Backgrounded => ClientState::Backgrounded,
        LogState::Disconnected => ClientState::Disconnected,
        LogState::Banned => ClientState::Banned,
    }
}

/// One shell round trip for every package on the pad: pidof, activity record,
/// and the new logcat events folded onto the session state from the last poll.
pub fn client_probes_stateful(
    cfg: &Config,
    pad_code: &str,
    packages: &[String],
    views: &mut std::collections::HashMap<String, crate::logscan::SessionView>,
) -> Result<std::collections::HashMap<String, ClientProbe>, String> {
    probe_round(cfg, pad_code, packages, views, true)
}

/// Stateless probe for one-off callers (UI state scan): folds the newest
/// markers currently in the logcat buffer, no cursor files involved.
pub fn client_probes(
    cfg: &Config,
    pad_code: &str,
    packages: &[String],
) -> Result<std::collections::HashMap<String, ClientProbe>, String> {
    ask_until_all_answered(packages, |left| {
        probe_round(cfg, pad_code, left, &mut std::collections::HashMap::new(), false)
    })
}

/// One answer has no room for every client's lines; ask again for the rest.
fn ask_until_all_answered<T>(
    packages: &[String],
    mut ask: impl FnMut(&[String]) -> Result<std::collections::HashMap<String, T>, String>,
) -> Result<std::collections::HashMap<String, T>, String> {
    let mut map = std::collections::HashMap::new();
    let mut left = packages.to_vec();
    loop {
        let got = ask(&left)?;
        let before = left.len();
        left.retain(|p| !got.contains_key(p.trim()));
        map.extend(got);
        if left.is_empty() || left.len() == before {
            return Ok(map);
        }
    }
}

fn probe_round(
    cfg: &Config,
    pad_code: &str,
    packages: &[String],
    views: &mut std::collections::HashMap<String, crate::logscan::SessionView>,
    incremental: bool,
) -> Result<std::collections::HashMap<String, ClientProbe>, String> {
    let mut map = std::collections::HashMap::new();
    let mut pkgs: Vec<&str> = packages
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if pkgs.is_empty() {
        return Ok(map);
    }
    pkgs.sort_unstable();
    pkgs.dedup();

    let cold: Vec<&str> = pkgs
        .iter()
        .copied()
        .filter(|p| !views.contains_key(*p))
        .collect();
    let script = probe_script(&pkgs, &cold, incremental);
    let out = run_script(cfg, pad_code, &script)?;
    let mut states: std::collections::HashMap<String, ClientState> =
        std::collections::HashMap::new();
    let mut acts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut fresh: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut events: std::collections::HashMap<String, Vec<crate::logscan::LogEvent>> =
        std::collections::HashMap::new();

    for line in out.lines() {
        let mut f = line.splitn(4, '|');
        let Some(tag) = f.next() else { continue };
        match tag {
            "STATE" => {
                let pkg = f.next().unwrap_or("").to_string();
                let kind = f.next().unwrap_or("dead");
                let st = if kind == "ok" {
                    ClientState::Starting
                } else {
                    ClientState::Dead
                };
                states.insert(pkg, st);
            }
            "ACT" => {
                let pkg = f.next().unwrap_or("").to_string();
                acts.insert(pkg, f.next().unwrap_or("").to_string());
            }
            "NEW" => {
                fresh.insert(f.next().unwrap_or("").to_string());
            }
            "EV" => {
                let pkg = f.next().unwrap_or("").to_string();
                let epoch: f64 = f.next().unwrap_or("0").trim().parse().unwrap_or(0.0);
                let payload = f.next().unwrap_or("");
                if incremental {
                    crate::journal::marker(&pkg, epoch, payload);
                }
                if let Some(ev) = crate::logscan::parse_line(epoch, payload) {
                    events.entry(pkg).or_default().push(ev);
                }
            }
            _ => {}
        }
    }

    let now = now_epoch();
    for pkg in &pkgs {
        let Some(&state) = states.get(*pkg) else {
            // Output was cut before this package: keep last poll's probe.
            continue;
        };
        let mut probe = ClientProbe::default();
        if let Some(act) = acts.get(*pkg) {
            probe.activity = act.clone();
        }
        if state == ClientState::Dead {
            map.insert((*pkg).to_string(), probe);
            continue;
        }
        let evs = events.get(*pkg).map(|v| v.as_slice()).unwrap_or(&[]);
        let view = crate::logscan::next_view(
            views.get(*pkg).cloned(),
            fresh.contains(*pkg),
            evs,
            now,
        );
        probe.state = state_of(view.state);
        probe.place_id = if view.place.is_empty() {
            "0".into()
        } else {
            view.place.clone()
        };
        probe.session_id = view.session.clone();
        probe.join_epoch = view.join_epoch;
        probe.ready_epoch = view.ready_epoch;
        probe.banned = view.banned;
        if let Some(d) = &view.last_disconnect {
            probe.last_disconnect_epoch = d.epoch;
            probe.disconnect_code = d.code;
        }
        views.insert((*pkg).to_string(), view);
        map.insert((*pkg).to_string(), probe);
    }
    Ok(map)
}

/// Every package whose task is `visible=true` in `am stack list`, on any screen.
pub fn visible_packages(cfg: &Config, pad_code: &str) -> Vec<String> {
    let script = r#"am stack list 2>/dev/null | sed -n 's/.*taskId=[0-9]*: \([^/]*\)\/.*visible=true.*/\1/p' | sort -u | tr '\n' ' ' | sed 's/^/VIS /'"#;
    let out = run_script(cfg, pad_code, script).unwrap_or_default();
    out.lines().filter_map(|l| l.strip_prefix("VIS ")).flat_map(str::split_whitespace).map(String::from).collect()
}

/// Just the state per package (see client_probes).
pub fn client_states(
    cfg: &Config,
    pad_code: &str,
    packages: &[String],
) -> Result<std::collections::HashMap<String, ClientState>, String> {
    Ok(client_probes(cfg, pad_code, packages)?
        .into_iter()
        .map(|(k, v)| (k, v.state))
        .collect())
}

/// Device-level health snapshot for the slow (30 s) checks.
#[derive(Clone, Debug, Default)]
pub struct Health {
    /// "Not Responding" windows; every screen has its own focus.
    pub not_responding: Vec<String>,
    pub awake: bool,
    pub mem_available_kb: u64,
    pub mem_total_kb: u64,
}

impl Health {
    pub fn is_stuck(&self, package: &str) -> bool {
        self.not_responding.iter().any(|w| w.contains(package))
    }
    pub fn mem_used_pct(&self) -> f32 {
        if self.mem_total_kb == 0 {
            0.0
        } else {
            100.0 * (1.0 - self.mem_available_kb as f32 / self.mem_total_kb as f32)
        }
    }
}

/// Stuck apps, wakefulness and memory in one round trip.
const HEALTH_SCRIPT: &str = concat!(
    "dumpsys window 2>/dev/null | grep mCurrentFocus | grep 'Not Responding' | sed 's/^/STUCK /'; ",
    "echo \"WAKE $(dumpsys power 2>/dev/null | grep -m1 mWakefulness)\"; ",
    "echo \"MEM $(grep -E 'MemTotal|MemAvailable' /proc/meminfo | tr '\n' ' ')\"",
);

pub fn health_probe(cfg: &Config, pad_code: &str) -> Health {
    let out = run_script(cfg, pad_code, HEALTH_SCRIPT).unwrap_or_default();
    let mut health = Health::default();
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("STUCK ") {
            health.not_responding.push(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("WAKE ") {
            health.awake = rest.contains("Awake");
        } else if let Some(rest) = line.strip_prefix("MEM ") {
            let nums: Vec<u64> = rest
                .split_whitespace()
                .filter_map(|w| w.parse().ok())
                .collect();
            if nums.len() >= 2 {
                health.mem_total_kb = nums[0];
                health.mem_available_kb = nums[1];
            }
        }
    }
    health
}

/// PNG of the current screen. The root shell's stdout drops outputs over
/// ~2000 chars, so the screenshot is written next to the app data and read
/// straight from the filesystem (the engine runs on the phone itself).
pub fn screenshot_png(cfg: &Config, pad_code: &str) -> Option<Vec<u8>> {
    if cfg.device_mode != DeviceMode::LocalShell {
        return None;
    }
    let path = crate::model::Config::screenshot_path();
    let script = format!(
        "screencap -p > \"{}\" 2>/dev/null; A=$(stat -c %u /data/data/com.monke.tool); chown $A:$A \"{}\" 2>/dev/null; chmod 600 \"{}\" 2>/dev/null; true",
        path.display(),
        path.display(),
        path.display()
    );
    let _ = run_script(cfg, pad_code, &script);
    let png = std::fs::read(&path).ok()?;
    if png.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(png)
    } else {
        None
    }
}

/// Stream Roblox logcat from the phone and wake the engine on every marker
/// line (event-driven polling; LocalShell only - no stream for remote pads).
pub fn spawn_logcat_events(
    cfg: &Config,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::sync::mpsc::Receiver<()> {
    // This is a wake-up, not an event payload: the next probe reads all the
    // markers. Keep at most one pending wake-up during a burst of join logs.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    if cfg.device_mode != DeviceMode::LocalShell {
        return rx;
    }
    std::thread::spawn(move || {
        let shell = root_shell();
        let Ok(child) = shell_command(shell, "exec logcat -T 1 -v epoch -s Roblox")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        watch_logcat(child, stop, tx);
    });
    rx
}

/// Own the child independently of the blocking reader. A quiet logcat never
/// produces another line to notice Stop, so the owner must terminate it.
fn watch_logcat(
    mut child: std::process::Child,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tx: std::sync::mpsc::SyncSender<()>,
) {
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    let reader_stop = stop.clone();
    let reader = std::thread::spawn(move || {
        read_logcat_events(std::io::BufReader::new(stdout), &reader_stop, tx);
    });
    while !stop.load(std::sync::atomic::Ordering::Relaxed) && !reader.is_finished() {
        match child.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            _ => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    // Do not join a pipe reader here: vendor su wrappers may leave a descendant
    // holding stdout. It exits on EOF or its next line without blocking Stop.
}

fn read_logcat_events(
    input: impl std::io::BufRead,
    stop: &std::sync::atomic::AtomicBool,
    tx: std::sync::mpsc::SyncSender<()>,
) {
    for line in input.lines() {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else { break };
        let epoch = line
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let Some(tag) = line.find("Roblox") else { continue };
        let Some(colon) = line[tag..].find(':') else { continue };
        let payload = line[tag + colon + 1..].trim_start();
        let is_event = crate::logscan::parse_line(epoch, payload).is_some();
        if is_event {
            match tx.try_send(()) {
                Ok(()) | Err(std::sync::mpsc::TrySendError::Full(())) => {}
                Err(std::sync::mpsc::TrySendError::Disconnected(())) => break,
            }
        }
    }
}

/// The login cookie inside raw bytes of the cookie database: the warning text
/// up to `|_`, then the token. The next columns follow without a gap (path `/`
/// and an expiry number), so stop at the first character a token cannot hold.
fn cookie_in(bytes: &[u8]) -> Option<String> {
    let text: String = bytes.iter().map(|b| *b as char).collect();
    let value = &text[text.find("_|WARNING")?..];
    let token = value.find("|_")? + 2;
    let len = value[token..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
        .unwrap_or(value.len() - token);
    (len > 0 && value[..token].is_ascii()).then(|| value[..token + len].to_string())
}

/// Full `.ROBLOSECURITY` cookie value per package (webhook accounts file +
/// on-device archive). The root shell writes it next to the app data and the
/// engine reads that file directly: the shell's stdout drops large outputs.
pub fn cookie_values(
    cfg: &Config,
    pad_code: &str,
    packages: &[String],
) -> std::collections::HashMap<String, String> {
    // The monitor and a dashboard request share one temp file per client.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = std::collections::HashMap::new();
    let mut pkgs: Vec<&str> = packages
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    pkgs.sort_unstable();
    pkgs.dedup();
    for pkg in pkgs {
        let tmp = crate::model::Config::cookie_cache_path(pkg);
        let out = tmp.display();
        let script = format!(
            "rm -f {out}; F=/data/data/{pkg}/app_webview/Default/Cookies; V=$(grep -aoE '_\\|WARNING[^[:space:]]+' \"$F\" 2>/dev/null | head -1); printf '%s' \"$V\" > {out}; A=$(stat -c %u /data/data/com.monke.tool); chown $A:$A {out} 2>/dev/null; chmod 600 {out} 2>/dev/null; true"
        );
        let _ = run_script(cfg, pad_code, &script);
        let bytes = std::fs::read(&tmp).unwrap_or_default();
        if let Some(value) = cookie_in(&bytes) {
            map.insert(pkg.to_string(), value);
        }
        let _ = std::fs::remove_file(&tmp);
    }
    map
}

// ---- executor heartbeat ---------------------------------------------------

/// The heartbeat script written into every autoexec folder it can find.
/// Executors expose `writefile`, which writes into their own workspace, so the
/// file name carries the username to keep two clients on one phone apart.
pub const HEARTBEAT_LUA: &str = r#"-- Monke Tool executor heartbeat: wait for game load + LocalPlayer, then write
-- immediately and keep updating every 0.5s. Retry startup errors while the
-- DataModel is still initializing (autoexec can run before the game is ready).
-- It runs only when the executor starts it: a copy queued for the next server
-- would report an executor that did not load there.
local env = getgenv and getgenv() or _G
if env.monke_heartbeat == game then return end
env.monke_heartbeat = game
local cap, fps, capped = MONKE_FPS_CAP, nil, true

-- Measures the FPS the game really runs at and keeps it at `cap`, if there is one. A way that
-- does not slow it down is followed by the next one.
local function limit(user)
  local mark = "monke_fps_" .. user .. ".txt"
  local function setting(n)
    local s = UserSettings():GetService("UserGameSettings")
    if not pcall(function() s.FramerateCap = n end) then sethiddenproperty(s, "FramerateCap", n) end
  end
  if cap <= 0 then
    -- Roblox keeps its own setting, so undo what an earlier cap left there.
    pcall(function()
      if isfile(mark) then
        setting(-1)
        delfile(mark)
      end
    end)
  end
  local ways = cap <= 0 and {} or {
    function() (setfpscap or set_fps_cap)(cap) end,
    function() setfflag("DFIntTaskSchedulerTargetFps", tostring(cap)) end,
    function()
      writefile(mark, "1")
      setting(cap)
    end,
  }
  local frames = 0
  game:GetService("RunService").RenderStepped:Connect(function() frames = frames + 1 end)
  local way, over = 1, 0
  while true do
    for i = 1, math.min(way, #ways) do pcall(ways[i]) end
    local from, at = frames, os.clock()
    task.wait(5)
    fps = math.floor((frames - from) / (os.clock() - at) + 0.5)
    if cap <= 0 or fps <= cap * 1.15 + 1 then
      over, capped = 0, true
    else
      over = over + 1
      if over >= 2 then
        if way < #ways then way, over = way + 1, 0 else capped = false end
      end
    end
  end
end

local limiting = false
-- The code in Roblox's error window ("Disconnected", "Connection Failed") while it is up.
local function trouble()
  local code
  pcall(function()
    for _, window in ipairs(game:GetService("CoreGui").RobloxPromptGui.promptOverlay:GetChildren()) do
      if window.Name == "ErrorPrompt" and window.Visible then
        for _, v in ipairs(window:GetDescendants()) do
          code = code or v:IsA("TextLabel") and v.Text:match("(%d%d%d)%s*%)") or nil
        end
      end
    end
  end)
  return code
end

local function beat()
  local Players = game:GetService("Players")
  repeat
    task.wait(0.5)
  until Players.LocalPlayer ~= nil and (game:IsLoaded() or trouble())
  if not limiting then
    limiting = true
    task.spawn(limit, Players.LocalPlayer.Name)
  end
  local counter = 0
  while true do
    pcall(function()
      local plr = Players.LocalPlayer
      if plr then
        local user = tostring(plr.Name)
        local place = 0
        local job = ""
        pcall(function() place = game.PlaceId or 0 end)
        pcall(function() job = tostring(game.JobId or "") end)
        counter = counter + 1
        -- 1 while the game is connected and no error window is up; left out when
        -- the executor can't look.
        local up = ""
        pcall(function()
          local on = game:GetService("NetworkClient"):FindFirstChildOfClass("ClientReplicator") ~= nil
          for _, window in ipairs(game:GetService("CoreGui").RobloxPromptGui.promptOverlay:GetChildren()) do
            if window.Name == "ErrorPrompt" and window.Visible then on = false end
          end
          up = on and ',"up":1' or ',"up":0'
        end)
        local code = trouble()
        if code then up = up .. ',"err":' .. code end
        local data = string.format(
          '{"t":%d,"counter":%d,"place":%d,"user":"%s","job":"%s"%s%s}',
          os.time(), counter, place, user, job, up,
          fps and string.format(',"fps":%d,"capped":%d', fps, capped and 1 or 0) or ""
        )
        if writefile then writefile("monke_exec_" .. user .. ".json", data) end
      end
    end)
    task.wait(0.5)
  end
end
while true do
  if pcall(beat) then break end
  task.wait(0.5)
end
"#;

/// [`HEARTBEAT_LUA`] with the FPS cap (0 leaves the FPS alone) from the settings.
fn heartbeat_lua(cap: u32) -> String {
    HEARTBEAT_LUA.replace("MONKE_FPS_CAP", &cap.to_string())
}

fn b64(input: &str) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = input.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18 & 63) as usize] as char);
        out.push(T[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6 & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Each client's own folders, where an executor built into it may keep its files.
fn client_dirs(cfg: &Config) -> String {
    let mut packages: Vec<&str> = cfg
        .accounts
        .iter()
        .map(|a| a.package_or_default())
        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_'))
        .collect();
    packages.sort();
    packages.dedup();
    packages.iter().map(|p| format!(" /data/data/{p} /storage/emulated/0/Android/data/{p}")).collect()
}

/// How many folders deep every search goes; a file can be in the deepest one.
const DEEP: u32 = 6;
/// Around an executor's own folder, where its files are.
const NEAR: u32 = 3;

/// `find` in `roots`. It leaves out Roblox's caches, thousands of files each, and
/// `Android`, the folders of all apps: the clients' own are roots themselves.
fn find_in(roots: &str, deep: u32, what: &str) -> String {
    if roots.is_empty() {
        return "true".into();
    }
    format!(r"find{roots} -maxdepth {deep} \( -name cache -o -name app_webview -o -name Android \) -prune -o {what} -print 2>/dev/null")
}

/// Lists the autoexec folders of any executor (the name differs between Arceus,
/// Delta, Hydrogen, ...), then how many entries root sees in the storage.
/// `/sdcard/` with the slash, because `find` does not follow the link itself.
fn find_autoexec(clients: &str) -> String {
    format!(
        r#"n() {{ grep -iE "/(autoexec|autoexecute|auto_exec|auto-exec)$"; }}; F=$({} | n); [ -z "$F" ] && F=$({} | n); echo "$F" | while read -r f; do [ -n "$f" ] && echo "DIR $f"; done; echo "SEEN $(ls /storage/emulated/0 2>/dev/null | wc -l)""#,
        find_in(&format!(" /storage/emulated/0{clients}"), DEEP, "-type d"),
        find_in(" /sdcard/", DEEP, "-type d")
    )
}

/// The folders the executors live in, as roots for [`find_in`]: the parents of
/// their autoexec folders. Empty until those were found.
static EXECUTORS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn homes_of(autoexec: &[String]) -> String {
    let mut homes: Vec<String> = autoexec
        .iter()
        .filter_map(|d| d.trim_end_matches('/').rsplit_once('/'))
        .map(|(home, _)| format!(" '{}'", home.replace('\'', r"'\''")))
        .collect();
    homes.sort();
    homes.dedup();
    homes.concat()
}

/// Where to look for the files of the running script: near the executors, or
/// everywhere.
fn find_files(cfg: &Config, name: &str, everywhere: bool) -> String {
    let homes = EXECUTORS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let what = format!("-type f -name '{name}'");
    if everywhere || homes.is_empty() {
        find_in(&format!(" /storage/emulated/0{}", client_dirs(cfg)), DEEP + 1, &what)
    } else {
        find_in(&homes, NEAR, &what)
    }
}

/// The autoexec folders, or why there are none.
fn parse_autoexec(out: &str) -> Result<Vec<String>, String> {
    let dirs: Vec<String> = out.lines().filter_map(|l| l.trim().strip_prefix("DIR ")).map(str::to_string).collect();
    if !dirs.is_empty() {
        return Ok(dirs);
    }
    match out.lines().find_map(|l| l.trim().strip_prefix("SEEN ")).map(str::trim) {
        None => Err("the phone did not answer the folder search".into()),
        Some("0") => Err("root cannot see the phone's storage".into()),
        Some(n) => Err(format!("no autoexec folder in the storage ({n} folders) or in the clients' own folders")),
    }
}

/// Copies the file `from` into one autoexec folder and compares the sizes.
fn place_script(from: &str, dir: &str) -> String {
    // A client can only read files in its own folder that are its own, with the
    // same SELinux label.
    let own = if dir.starts_with("/data/") {
        r#" && chown "$(stat -c %u:%g .)" monke_heartbeat.lua && { chcon "$(ls -Zd . | tr ' ' '\n' | grep -m1 :)" monke_heartbeat.lua 2>/dev/null; true; }"#
    } else {
        ""
    };
    let dir = dir.replace('\'', r"'\''");
    // monke_prompt.lua: versions 0.6.4 to 0.6.24 put it there.
    format!("cd '{dir}' && rm -f monke_prompt.lua && cat '{from}' > monke_heartbeat.lua && [ $(wc -c < monke_heartbeat.lua) -eq $(wc -c < '{from}') ]{own} && echo ok")
}

/// Copy the heartbeat script into every autoexec folder found: how many have
/// it now, or why none has. Monke writes it as a file of its own first (the FPS
/// cap is part of it); as text in a root command it was too long.
pub fn install_heartbeat_script(cfg: &Config, pad_code: &str) -> Result<usize, String> {
    if cfg.device_mode != DeviceMode::LocalShell {
        return Err("only Monke on the phone itself can install the script".into());
    }
    let dirs = parse_autoexec(&run_script(cfg, pad_code, &find_autoexec(&client_dirs(cfg)))?)?;
    *EXECUTORS.lock().unwrap_or_else(|e| e.into_inner()) = homes_of(&dirs);
    let file = Config::data_dir().join("monke_heartbeat.lua");
    std::fs::write(&file, heartbeat_lua(cfg.client_fps_cap))
        .map_err(|e| format!("Monke could not save the script: {e}"))?;
    let mut failed = String::new();
    let mut installed = 0;
    for dir in &dirs {
        match run_script(cfg, pad_code, &place_script(&file.to_string_lossy(), dir)) {
            Ok(out) if out.lines().any(|l| l.trim() == "ok") => installed += 1,
            Ok(out) => failed = format!("could not copy the script into {dir}: {}", truncate(out.trim(), 80)),
            Err(e) => failed = format!("could not copy the script into {dir}: {e}"),
        }
    }
    if installed > 0 { Ok(installed) } else { Err(failed) }
}

/// Find executor workspace folders where `writefile` places output files.
pub fn detect_workspace_dirs(cfg: &Config, pad_code: &str) -> Vec<String> {
    let script = r#"find /storage/emulated/0 /sdcard -maxdepth 3 -type d 2>/dev/null | grep -iE "/(workspace|workspaces)$""#;
    let out = run_script(cfg, pad_code, script).unwrap_or_default();
    let mut dirs: Vec<String> = out
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| {
            !l.is_empty()
                && (l.starts_with("/storage/emulated/0") || l.starts_with("/sdcard"))
        })
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Write a per-join token request file into every executor workspace. The
/// heartbeat Lua reads it and must echo this token back in its heartbeat file.
pub fn write_exec_request(
    cfg: &Config,
    pad_code: &str,
    user: &str,
    token: &str,
) -> usize {
    let dirs = detect_workspace_dirs(cfg, pad_code);
    let user = user.trim().replace(['\'', '/', ' '], "");
    let mut written = 0;
    for d in &dirs {
        let json = format!("{{\"token\":\"{}\"}}", token);
        let script = format!(
            "echo {} | base64 -d > \"{}/monke_req_{}.json\" 2>/dev/null && chmod 666 \"{}/monke_req_{}.json\" 2>/dev/null && echo ok",
            b64(&json),
            d,
            user,
            d,
            user
        );
        if run_script(cfg, pad_code, &script)
            .map(|o| o.contains("ok"))
            .unwrap_or(false)
        {
            written += 1;
        }
    }
    written
}

#[derive(Clone, Default)]
pub struct Heartbeat {
    pub t: i64,
    pub token: String,
    /// Measured FPS, and whether the cap holds (true without one).
    pub fps: Option<(u32, bool)>,
    /// The server (`game.JobId`) the script runs in.
    pub job: String,
    /// The game's own word on being connected; only used to overrule the log.
    pub up: Option<bool>,
    /// Code in Roblox's error window while that is on the screen.
    pub err: Option<u32>,
}

/// Delete the old heartbeat file(s) before arming a new executor check.
/// Because the Lua loop rewrites the file every 2s while in game, a missing
/// file after the join timeout means the executor did not inject.
pub fn clear_heartbeats(cfg: &Config, pad_code: &str, users: &[String]) {
    let known = BEAT_FILES.lock().unwrap_or_else(|e| e.into_inner()).files.clone();
    let mut script = String::new();
    for u in users {
        let u = u.trim().replace(['\'', '/', ' '], "");
        if u.is_empty() {
            continue;
        }
        for (_, f) in known.iter().filter(|(user, _)| *user == u) {
            script += &format!("rm -f '{f}'; ");
        }
        script += &format!(r#"{} | while read -r f; do rm -f "$f"; done; "#, find_files(cfg, &format!("monke_exec_{u}.json"), false));
    }
    if !script.is_empty() {
        let _ = run_script(cfg, pad_code, &script);
    }
}

/// Where each account's heartbeat file is, and when they were last searched.
/// Reading a known file costs next to nothing, a look near the executors
/// little, and a search of the whole storage reads thousands of folders.
struct BeatFinder {
    files: BeatFiles,
    near: Option<Instant>,
    everywhere: Option<Instant>,
}
static BEAT_FILES: std::sync::Mutex<BeatFinder> = std::sync::Mutex::new(BeatFinder { files: Vec::new(), near: None, everywhere: None });
const BEAT_NEAR_EVERY: Duration = Duration::from_secs(15);
const BEAT_EVERYWHERE_EVERY: Duration = Duration::from_secs(120);
/// The Lua script writes every half second.
const BEAT_OLD_SECS: i64 = 15;

/// (account, file); two executors can each have a file for the same account.
type BeatFiles = Vec<(String, String)>;

/// Reads the known `files` and those the command `find` lists, if any.
fn heartbeat_script(files: &BeatFiles, find: Option<&str>) -> String {
    let mut s = String::from(r#"b() { M=$(stat -c %Y "$1" 2>/dev/null); [ -n "$M" ] && echo "HB $M $1" && head -c 400 "$1" 2>/dev/null | tr -d '\n' && echo; }; "#);
    for (_, f) in files {
        s += &format!("b '{f}'; ");
    }
    if let Some(find) = find {
        s += &format!(r#"{find} | while read -r f; do b "$f"; done; "#);
    }
    s + "true"
}

/// The newest beat of each account, and the file of every one.
fn parse_heartbeats(out: &str) -> (std::collections::HashMap<String, Heartbeat>, BeatFiles) {
    let mut map = std::collections::HashMap::<String, Heartbeat>::new();
    let mut files = Vec::new();
    let mut lines = out.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((mtime, path)) = line.strip_prefix("HB ").and_then(|l| l.split_once(' ')) else { continue };
        let Some(user) = path.rsplit('/').next().and_then(|f| f.strip_prefix("monke_exec_")?.strip_suffix(".json")) else { continue };
        let json = lines.next_if(|l| !l.starts_with("HB ")).unwrap_or("");
        let after = |key: &str| json.split_once(key).map(|(_, rest)| rest.trim_start());
        let t = after("\"t\":")
            .and_then(|r| r[..r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())].parse::<i64>().ok())
            .unwrap_or(0)
            .max(mtime.parse().unwrap_or(0));
        let number = |key: &str| after(key).and_then(|r| r[..r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())].parse::<u32>().ok());
        let fps = number("\"fps\":").map(|n| (n, number("\"capped\":") != Some(0)));
        let up = number("\"up\":").map(|n| n == 1);
        let err = number("\"err\":");
        let job = after("\"job\":").and_then(|r| r.split('"').nth(1)).unwrap_or("").to_string();
        let token = after("\"token\":").and_then(|r| r.split('"').nth(1)).unwrap_or("").to_string();
        // The path goes into a root shell script again.
        if !path.contains('\'') {
            files.push((user.to_string(), path.to_string()));
        }
        let beat = map.entry(user.to_string()).or_default();
        if t >= beat.t || beat.token.is_empty() {
            if t >= beat.t {
                beat.fps = fps;
                beat.up = up;
                beat.err = err;
                beat.job = job;
            }
            beat.t = t.max(beat.t);
            if !token.is_empty() {
                beat.token = token;
            }
        }
    }
    files.sort();
    files.dedup();
    (map, files)
}

/// Read `monke_exec_<user>.json` from every executor workspace on the phone.
/// Returns user -> stamped heartbeat (timestamp + join token).
pub fn read_heartbeats(
    cfg: &Config,
    pad_code: &str,
    users: &[String],
) -> std::collections::HashMap<String, Heartbeat> {
    if users.is_empty() {
        return Default::default();
    }
    let mut known = BEAT_FILES.lock().unwrap_or_else(|e| e.into_inner());
    let watched: BeatFiles = known.files.iter().filter(|(u, _)| users.contains(u)).cloned().collect();
    let run = |files: &BeatFiles, search: Option<&str>| parse_heartbeats(&run_script(cfg, pad_code, &heartbeat_script(files, search)).unwrap_or_default());
    let (map, _) = if watched.is_empty() { Default::default() } else { run(&watched, None) };
    // An account without a fresh beat may have its file somewhere else by now.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let silent = users.iter().any(|u| map.get(u).is_none_or(|b| now - b.t > BEAT_OLD_SECS));
    let due = |last: Option<Instant>, every: Duration| last.is_none_or(|at| at.elapsed() >= every);
    if !silent || !due(known.near, BEAT_NEAR_EVERY) {
        return map;
    }
    let everywhere = due(known.everywhere, BEAT_EVERYWHERE_EVERY);
    if !everywhere && EXECUTORS.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return map;
    }
    let (all, files) = run(&known.files, Some(&find_files(cfg, "monke_exec_*.json", everywhere)));
    known.files = files;
    known.near = Some(Instant::now());
    if everywhere {
        known.everywhere = known.near;
    }
    all
}

/// Says for each package whether it is installed, after the line `LIST` that
/// proves the phone gave its full list (Monke itself is in it). A clone in
/// another user's space is only seen by its folder.
fn installed_script(packages: &[String]) -> String {
    format!(
        r#"L=$(pm list packages 2>/dev/null); case "$L" in *package:com.monke.tool*) echo LIST;; *) exit 0;; esac; for p in {}; do if echo "$L" | grep -qxF "package:$p"; then echo "PKG $p yes"; elif ls -d /data/user/[1-9]*/$p >/dev/null 2>&1; then echo "PKG $p yes"; else echo "PKG $p no"; fi; done"#,
        packages.join(" ")
    )
}

fn parse_installed(out: &str) -> Option<Vec<(String, bool)>> {
    let mut lines = out.lines().map(str::trim);
    lines.by_ref().find(|l| *l == "LIST")?;
    Some(
        lines
            .filter_map(|l| l.strip_prefix("PKG ")?.rsplit_once(' '))
            .map(|(p, yes)| (p.to_string(), yes == "yes"))
            .collect(),
    )
}

/// `None`: the phone did not give its list. The name must be checked before.
pub fn is_installed(package: &str) -> Option<bool> {
    let out = run_on_this_device(&installed_script(&[package.to_string()])).ok()?;
    parse_installed(&out)?.first().map(|(_, there)| *there)
}

/// Close a client and remove it with its data, for [`uninstall_result`]. Monke may
/// not have noticed a new login yet, so the phone's own files are asked first.
pub fn uninstall_script(package: &str) -> String {
    let p = package.trim();
    format!(
        r#"if tr , '\n' 2>/dev/null < /data/data/{p}/files/appData/LocalStorage/appStorage.json | grep -qE '"UserId"[[:space:]]*:[[:space:]]*"?[1-9]'; then echo "SIGNED_IN {p}"; else {}; echo "SAID $(pm uninstall {p} 2>&1 | tail -n 1)"; {}; fi"#,
        kill_script(p),
        installed_script(&[p.to_string()])
    )
}

/// The phone's list decides: an app that is gone is a success, whatever was said.
pub fn uninstall_result(out: &str) -> Result<(), String> {
    let said = out.lines().find_map(|l| l.trim().strip_prefix("SAID ")).unwrap_or("").trim();
    match parse_installed(out).and_then(|l| l.first().map(|(_, there)| *there)) {
        Some(false) => Ok(()),
        None if said == "Success" => Ok(()),
        // Only the updates of an app that came with the phone can go.
        Some(true) if said == "Success" => Err("Android kept it: it came with this phone, or belongs to another user".into()),
        _ if said.is_empty() => Err("the phone did not answer. Try again.".into()),
        _ => Err(format!("Android refused: {}", truncate(said, 160))),
    }
}

/// Which clients were uninstalled, told by several looks.
#[derive(Default)]
pub struct Uninstalled {
    missed: std::collections::HashMap<String, u32>,
    at: Option<Instant>,
}

impl Uninstalled {
    /// Two in a row: an update takes a package away for a moment.
    const SURE: u32 = 2;

    fn note(&mut self, seen: Vec<(String, bool)>) {
        for (pkg, there) in seen {
            if there {
                self.missed.remove(&pkg);
            } else {
                *self.missed.entry(pkg).or_insert(0) += 1;
            }
        }
    }

    /// Ask the phone about `packages`, every 30 s, sooner after a first miss.
    pub fn look(&mut self, cfg: &Config, pad_code: &str, packages: &[String]) {
        let unsure = self.missed.values().any(|n| *n < Self::SURE);
        let ok = |p: &String| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
        let packages: Vec<String> = packages.iter().filter(|p| ok(p)).cloned().collect();
        if packages.is_empty() || !unsure && self.at.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        if let Some(seen) = run_script(cfg, pad_code, &installed_script(&packages)).ok().and_then(|o| parse_installed(&o)) {
            self.at = Some(Instant::now());
            self.note(seen);
        }
    }

    pub fn gone(&self) -> Vec<String> {
        self.missed.iter().filter(|(_, n)| **n >= Self::SURE).map(|(p, _)| p.clone()).collect()
    }
}

pub fn detect_accounts(cfg: &Config, pad_code: &str) -> Result<Vec<DetectedApp>, String> {
    // Root-shell calls on these cloud phones can occasionally return empty or
    // fail while the app is busy; retry instead of reporting "no accounts".
    let mut last_err: Option<String> = None;
    for attempt in 0..3 {
        match run_script(cfg, pad_code, STORAGE_SCAN) {
            Ok(out) => {
                let mut found: Vec<DetectedApp> = Vec::new();
                for line in out.lines() {
                    let line = line.trim();
                    if !line.starts_with("APP|") {
                        continue;
                    }
                    let parts: Vec<&str> = line.split('|').collect();
                    if parts.len() < 4 {
                        continue;
                    }
                    let path = parts[1].trim();
                    let username = parts[2].trim().trim_matches('"').trim();
                    let user_id = parts[3].trim().trim_matches('"').trim();
                    if username.is_empty() || user_id.is_empty() {
                        continue;
                    }
                    let Some(package) = package_from_path(path) else {
                        continue;
                    };
                    if found.iter().any(|d| d.package == package) {
                        continue;
                    }
                    found.push(DetectedApp {
                        package,
                        path: path.to_string(),
                        username: username.to_string(),
                        user_id: user_id.to_string(),
                        pad_code: pad_code.trim().to_string(),
                    });
                }
                if !found.is_empty() || attempt == 2 {
                    found.sort_by(|a, b| a.package.cmp(&b.package));
                    return Ok(found);
                }
            }
            Err(e) => last_err = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(350));
    }
    Err(last_err.unwrap_or_else(|| "account scan failed".to_string()))
}

/// `/data/data/<pkg>/…` or `/data/user/<uid>/<pkg>/…` -> `<pkg>`.
fn package_from_path(path: &str) -> Option<String> {
    let p: Vec<&str> = path.split('/').collect();
    if p.len() >= 5 && p[1] == "data" && p[2] == "data" {
        Some(p[3].to_string())
    } else if p.len() >= 6 && p[1] == "data" && p[2] == "user" {
        Some(p[4].to_string())
    } else {
        None
    }
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string()
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// Build the command that force-restarts a Roblox client into `server`.
///
/// Roblox only honours the deep link with an explicit `VIEW` action and
/// activity component, which is why the plain `monkey`/launcher path fails.
/// Shell functions. `d pkg` prints the numbers of the screens this package has
/// activities on. `k pkg` closes it: force-stop clears the task and AppCloner's
/// services in one atomic step (no stale dead task for the next deep link to
/// collide with, and no PersistentAppService ghost respawn).
///
/// On these phones closing the app in front of the phone's own screen closes
/// every app. A client on its own screen never is that app. One that is on
/// screen 0 (opened by hand, or its screen went away) gets Monke in front of it
/// first, for at most 3 s.
const CLOSE_FNS: &str = r#"d() { dumpsys activity activities 2>/dev/null | awk -v p="u0 $1/" '/^ *Display #/ { n = $2; gsub(/[^0-9]/, "", n) } /Hist +#/ && index($0, p) && !(n in seen) { seen[n]; print n }' | sort -n | tr '\n' ' '; }; k() { case " $(d $1)" in *" 0 "*) am start -f 0x10020000 -n com.monke.tool/.MainActivity >/dev/null 2>&1; i=0; while [ $i -lt 15 ] && dumpsys activity activities 2>/dev/null | grep ResumedActivity | grep -q " $1/"; do sleep 0.2; i=$((i+1)); done;; esac; am force-stop $1 >/dev/null 2>&1; }"#;

/// Close one client.
pub fn kill_script(package: &str) -> String {
    format!("{CLOSE_FNS}; k {}; true", package.trim())
}

/// Close one client and delete its WebView auth cookies (+ appStorage so Monke
/// stops seeing the old signed-in account).
pub fn logout_only_script(package: &str) -> String {
    let pkg = package.trim();
    let stop = kill_script(pkg);
    let wait = wait_dead_task_script(pkg);
    format!(
        r#"{stop}; {wait}; rm -f /data/data/{pkg}/app_webview/Default/Cookies /data/data/{pkg}/app_webview/Default/Cookies-journal /data/data/{pkg}/files/appData/LocalStorage/appStorage.json; k {pkg}; [ -e /data/data/{pkg}/app_webview/Default/Cookies ] && echo "LOGIN_KEPT {pkg}"; true"#
    )
}

/// Puts the activity behind the client's launcher icon into `$A`.
pub fn launcher_step(pkg: &str) -> String {
    format!(
        r#"A=$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER {pkg} 2>/dev/null | tail -1); case "$A" in {pkg}/*) ;; *) A={pkg}/com.roblox.client.startup.LauncherAliasMain ;; esac"#
    )
}

/// Where the Roblox app itself looks for flags to override when it starts. One
/// file for every client.
const FLAGS_FILE: &str = "/data/local/tmp/ClientAppSettings.json";
const FPS_FLAG: &str = "DFIntTaskSchedulerTargetFps";

/// Optional low-detail graphics flags written when `low_detail_flags` is enabled,
/// and removed again when disabled (leaving other flags untouched).
const LOW_DETAIL_FLAGS: [(&str, &str); 12] = [
    ("DFIntDebugFRMQualityLevelOverride", "1"),
    ("DFFlagTextureQualityOverrideEnabled", "True"),
    ("DFIntTextureQualityOverride", "0"),
    ("FIntDebugForceMSAASamples", "1"),
    ("DFFlagDebugPauseVoxelizer", "True"),
    ("FFlagDebugSkyGray", "True"),
    ("FIntFRMMaxGrassDistance", "0"),
    ("FIntFRMMinGrassDistance", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistance", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL12", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL23", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL34", "0"),
];

/// The flags file with the FPS cap (0: without) and optional low-detail flags.
/// Flags someone else put there stay. `None`: nothing to change.
fn flags_with(old: &str, cap: u32, low_detail: bool) -> Option<String> {
    let mut flags: serde_json::Map<String, Value> = if old.trim().is_empty() {
        Default::default()
    } else {
        // Not ours to repair.
        serde_json::from_str(old.trim()).ok()?
    };
    let before = flags.clone();
    if cap == 0 {
        flags.remove(FPS_FLAG);
    } else {
        flags.insert(FPS_FLAG.into(), cap.to_string().into());
    }
    if low_detail {
        for (name, value) in LOW_DETAIL_FLAGS {
            flags.insert(name.into(), value.into());
        }
    } else {
        for (name, value) in LOW_DETAIL_FLAGS {
            if flags.get(name).and_then(Value::as_str) == Some(value) {
                flags.remove(name);
            }
        }
    }
    (flags != before).then(|| Value::Object(flags).to_string())
}

/// Puts the FPS cap and optional low-detail flags where Roblox reads them at its next start.
pub fn write_flags(cfg: &Config, pad_code: &str) -> Result<(), String> {
    let old = run_script(cfg, pad_code, &format!("cat {FLAGS_FILE} 2>/dev/null; true"))?;
    let Some(new) = flags_with(&old, cfg.client_fps_cap, cfg.low_detail_flags) else { return Ok(()) };
    let script = if new == "{}" {
        format!("rm -f {FLAGS_FILE}; echo ok")
    } else {
        format!("echo {} | base64 -d > {FLAGS_FILE} && chmod 644 {FLAGS_FILE} && echo ok", b64(&new))
    };
    match run_script(cfg, pad_code, &script) {
        Ok(o) if o.contains("ok") => Ok(()),
        Ok(o) => Err(o.trim().to_string()),
        Err(e) => Err(e),
    }
}

/// Open a logged-out client the way its launcher icon does, so it lands on
/// Roblox's sign-up / log-in page (the place deep link would not). The clones
/// use `LauncherAliasMain`, the plain Roblox app another activity, so the
/// phone is asked which one it is.
pub fn login_launch_script(package: &str) -> String {
    let pkg = package.trim();
    let place = crate::clients::place_step(pkg);
    let launcher = launcher_step(pkg);
    format!("{place}; {launcher}; {}", start_launcher_step(pkg, &crate::screens::flag(pkg)))
}

/// Starts `$A` and waits for the client's process. On a loaded phone that took longer
/// than the 10 s this once allowed, and an open client was reported as not opened.
/// 10 s are left for a start Android itself refuses.
fn start_launcher_step(pkg: &str, screen: &str) -> String {
    format!(
        r#"W=45; case "$(am start {screen}-a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n "$A" 2>&1)" in *Error*|*Exception*) W=10 ;; esac; E=$(($(date +%s)+W)); while [ -z "$(pidof {pkg})" ]; do [ $(date +%s) -ge $E ] && {{ echo "OPEN_FAILED {pkg}"; break; }}; sleep 0.3; done; true"#
    )
}

/// Open Roblox itself in this client, signed in or not, without joining a game: a leftover background process goes
/// first, so the window settings and the start are clean.
pub fn open_signed_out_script(package: &str) -> String {
    let pkg = package.trim();
    format!("{}; {}; {}", kill_script(pkg), wait_dead_task_script(pkg), login_launch_script(pkg))
}

/// Raw kill-all command for a list of packages.
pub fn kill_all_script(packages: &[String]) -> String {
    let list: Vec<String> = packages
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let mut out = format!("{CLOSE_FNS}; ");
    for p in &list {
        out.push_str(&format!("k {p}; "));
    }
    out.push_str("true");
    out
}

/// BootReceiver / foreground: bring Monke to the front without a new task.
pub fn open_monke_script() -> String {
    "am start -f 0x10020000 -n com.monke.tool/.MainActivity >/dev/null 2>&1; sleep 1; true"
        .to_string()
}

/// After killing a client, wait for Android to finish removing its dead task
/// before sending the deep link. Starting the deep link while the old task's
/// `proc died without state saved` cleanup is still in flight makes ActivityManager
/// reuse the dying task ("bringingFoundTaskToFront"), then remove it — the
/// launch is lost and only AppCloner's PersistentAppService process survives.
pub fn wait_dead_task_script(package: &str) -> String {
    let pkg = package.trim();
    format!(
        r#"i=0; while [ $i -lt 50 ]; do T=$(am stack list 2>/dev/null | grep -a "taskId=.*: {pkg}/" | head -1); [ -z "$T" ] && break; sleep 0.2; i=$((i+1)); done"#
    )
}

/// Wait (0.2 s ticks, max 10 s) until none of the packages has a process.
pub fn wait_pids_gone_script(packages: &[String]) -> String {
    let list: Vec<String> = packages
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if list.is_empty() {
        return "true".to_string();
    }
    format!(
        "i=0; while [ $i -lt 50 ]; do N=0; for p in {}; do [ -n \"$(pidof $p)\" ] && N=1; done; [ $N = 0 ] && break; sleep 0.2; i=$((i+1)); done; true",
        list.join(" ")
    )
}

/// Open the place in this client:
/// `am start -a android.intent.action.VIEW -n <pkg>/<activity> -d <deep link>`.
/// `server` accepts a place id, a roblox:// link, a private-server link or a
/// share link (see `model::parse_target`).
fn join_step(package: &str, server: &str) -> Option<String> {
    let pkg = package.trim();
    let link = crate::model::parse_target(server);
    (!link.is_empty()).then(|| {
        format!(
            "am start {}-a android.intent.action.VIEW -n {pkg}/{} -d \"{link}\"",
            crate::screens::flag(pkg),
            crate::model::ROBLOX_ACTIVITY
        )
    })
}

/// Close the client, wait until its dead task is gone, then open the place.
/// Without a place to join, a client that runs is left alone.
pub fn launch_sequence(package: &str, server: &str) -> String {
    let pkg = package.trim();
    let Some(join) = join_step(pkg, server) else {
        return format!("echo \"BAD_TARGET {pkg}\"; false");
    };
    format!("{}; {}; {}; {join}", kill_script(pkg), wait_dead_task_script(pkg), crate::clients::place_step(pkg))
}

/// `pidof` every package in one round trip.
pub fn running_script(packages: &[String]) -> String {
    let checks: Vec<String> = packages
        .iter()
        .map(|p| format!("echo P|{p}|$(pidof {} | tr ' ' ',' )", p.trim()))
        .collect();
    checks.join("; ")
}

/// One shell round trip per phone. Two `/proc/stat` reads 400 ms apart give a
/// real CPU percentage; everything else is a single cheap file read.
const TELEMETRY_SCRIPT: &str = concat!(
    "echo \"STAT1 $(head -1 /proc/stat)\"; ",
    "sleep 0.4; ",
    "echo \"STAT2 $(head -1 /proc/stat)\"; ",
    "echo \"MEM $(free -m | grep -i ^Mem)\"; ",
    "echo \"SWAP $(free -m | grep -i ^Swap)\"; ",
    "echo \"DISK $(df -k /data | tail -n 1)\"; ",
    "echo \"LOAD $(cat /proc/loadavg)\"; ",
    "echo \"CLIENTS $(pidof com.roblox.client free.nokaA free.nokaB 2>/dev/null | wc -w)\"; ",
    "RX=0; TX=0; for i in $(ls /sys/class/net); do ",
    "[ \"$i\" = lo ] && continue; ",
    "RX=$((RX+$(cat /sys/class/net/$i/statistics/rx_bytes 2>/dev/null || echo 0))); ",
    "TX=$((TX+$(cat /sys/class/net/$i/statistics/tx_bytes 2>/dev/null || echo 0))); done; ",
    "echo \"NET $RX $TX\"; ",
    "echo \"TEMP $(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null || echo 0)\""
);

fn stat_pair(line: &str) -> Option<(f32, f32)> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 6 {
        return None;
    }
    let v = |i: usize| parts.get(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.0);
    let total: f32 = (1..=8).map(v).sum();
    let idle = v(4) + v(5);
    Some((total, idle))
}

pub fn telemetry(cfg: &Config, pad_code: &str, name: &str) -> Result<Telemetry, String> {
    let out = run_script(cfg, pad_code, TELEMETRY_SCRIPT)?;
    let mut t = Telemetry {
        pad_code: pad_code.to_string(),
        name: name.to_string(),
        checked_at: Some(std::time::Instant::now()),
        ..Default::default()
    };

    let mut s1 = None;
    let mut s2 = None;

    for line in out.lines() {
        let line = line.trim();
        let (key, rest) = match line.split_once(' ') {
            Some(kv) => kv,
            None => continue,
        };
        match key {
            "STAT1" => s1 = stat_pair(rest),
            "STAT2" => s2 = stat_pair(rest),
            "MEM" => {
                let p: Vec<&str> = rest.split_whitespace().collect();
                if p.len() >= 3 {
                    t.mem_total_mb = p[1].parse().unwrap_or(0);
                    t.mem_used_mb = p[2].parse().unwrap_or(0);
                }
            }
            "SWAP" => {
                let p: Vec<&str> = rest.split_whitespace().collect();
                if p.len() >= 3 {
                    t.swap_total_mb = p[1].parse().unwrap_or(0);
                    t.swap_used_mb = p[2].parse().unwrap_or(0);
                }
            }
            "DISK" => {
                let p: Vec<&str> = rest.split_whitespace().collect();
                if p.len() >= 3 {
                    let total: f32 = p[1].parse().unwrap_or(0.0);
                    let used: f32 = p[2].parse().unwrap_or(0.0);
                    t.disk_total_gb = total / 1024.0 / 1024.0;
                    t.disk_used_gb = used / 1024.0 / 1024.0;
                }
            }
            "LOAD" => {
                let p: Vec<&str> = rest.split_whitespace().collect();
                t.load1 = p.first().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                t.load5 = p.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                t.load15 = p.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.0);
            }
            "CLIENTS" => t.clients = rest.trim().parse().unwrap_or(0),
            "NET" => {
                let p: Vec<&str> = rest.split_whitespace().collect();
                t.rx_total = p.first().and_then(|v| v.parse().ok()).unwrap_or(0);
                t.tx_total = p.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "TEMP" => {
                let milli: f32 = rest.trim().parse().unwrap_or(0.0);
                t.temp_c = milli / 1000.0;
            }
            _ => {}
        }
    }

    if let (Some((t1, i1)), Some((t2, i2))) = (s1, s2) {
        let dt = t2 - t1;
        if dt > 0.0 {
            t.cpu_pct = (100.0 * (1.0 - (i2 - i1) / dt)).clamp(0.0, 100.0);
        }
    }

    if t.mem_total_mb == 0 && t.disk_total_gb == 0.0 {
        return Err("device returned no telemetry".into());
    }
    Ok(t)
}

#[cfg(test)]
mod tests {

    #[test]
    fn logcat_bursts_keep_one_pending_wakeup_and_allow_the_next() {
        use std::sync::{atomic::AtomicBool, mpsc};
        let marker = "123.0 42 42 I Roblox: 2026-12-23T03:19:38.316Z,886.67,1,6 [FLog::Output] Server RobloxGitHash: abc\n";
        let stop = AtomicBool::new(false);
        let (tx, rx) = mpsc::sync_channel(1);
        // No consumer while 100,000 lines arrive: this must neither block the
        // reader nor retain 100,000 obsolete wake-ups after a probe.
        super::read_logcat_events(std::io::Cursor::new(marker.repeat(100_000)), &stop, tx.clone());
        assert_eq!(rx.try_recv(), Ok(()));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        super::read_logcat_events(std::io::Cursor::new(marker), &stop, tx);
        assert_eq!(rx.recv(), Ok(()));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn logcat_stop_terminates_a_silent_child() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
        use std::time::Duration;
        #[cfg(windows)]
        let mut command = {
            let mut c = std::process::Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep -Seconds 60"]);
            c
        };
        #[cfg(not(windows))]
        let mut command = {
            let mut c = std::process::Command::new("sleep");
            c.arg("60");
            c
        };
        let child = command.stdout(std::process::Stdio::piped()).spawn().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::channel();
        let worker_stop = stop.clone();
        let worker = std::thread::spawn(move || {
            super::watch_logcat(child, worker_stop, tx);
            done_tx.send(()).unwrap();
        });
        stop.store(true, Ordering::Relaxed);
        done_rx.recv_timeout(Duration::from_secs(3)).expect("silent child must stop without another line");
        worker.join().unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)), Err(mpsc::RecvTimeoutError::Disconnected));
    }

    #[test]
    fn every_kind_of_su_gets_the_script_as_one_argument() {
        assert_eq!(shell_argv("su", "id; ls"), ["su", "-c", "id; ls"]);
        assert_eq!(shell_argv("su 0 sh", "id; ls"), ["su", "0", "sh", "-c", "id; ls"]);
    }

    #[test]
    fn the_root_message_names_what_the_phone_said() {
        let gone = |c: &str| (c.to_string(), "No such file or directory (os error 2)".to_string());
        let denied = ("su".to_string(), "Permission denied".to_string());
        let r = RootReport { shell: None, failures: vec![gone("/system/bin/vu"), denied] };
        assert_eq!(r.summary(), "no root (su: Permission denied)");
        let r = RootReport { shell: None, failures: vec![gone("su")] };
        assert!(r.summary().contains("no su program"));
    }
    use super::{ClientProbe, ClientState, RootReport, shell_argv};

    #[test]
    fn cookie_ends_where_the_next_database_column_starts() {
        let db = b"\x00.roblox.com.ROBLOSECURITY_|WARNING:-DO-NOT-SHARE-THIS.--Items.|_CAEaAhAB.x_y-Z9//\x01\xf3 more";
        let want = "_|WARNING:-DO-NOT-SHARE-THIS.--Items.|_CAEaAhAB.x_y-Z9";
        assert_eq!(super::cookie_in(db).as_deref(), Some(want));
        assert_eq!(super::cookie_in(want.as_bytes()).as_deref(), Some(want));
        assert_eq!(super::cookie_in(b"_|WARNING:-cut"), None);
        assert_eq!(super::cookie_in(b""), None);
    }

    /// Probe as `probe_round` would build it from these log lines.
    fn probe_of(lines: &[&str]) -> ClientProbe {
        let events: Vec<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| crate::logscan::parse_line(1000.0 + i as f64, l))
            .collect();
        let v = crate::logscan::fold(&events, 1000.0 + lines.len() as f64);
        ClientProbe {
            state: super::state_of(v.state),
            join_epoch: v.join_epoch,
            ready_epoch: v.ready_epoch,
            last_disconnect_epoch: v.last_disconnect.map(|d| d.epoch).unwrap_or(0.0),
            ..Default::default()
        }
    }

    // Marker lines of one teleport, Astral-5, 2026-12-23.
    const TELEPORT: [&str; 8] = [
        "2026-12-23T03:19:19.074Z,867.430847,a1fcdd50,6,Info [FLog::UgcExperienceController] UgcExperienceController: doTeleport: url",
        "2026-12-23T03:19:19.127Z,867.483459,a1fcdd50,6,Info [FLog::UgcExperienceController] UgcExperienceController: finishTeleportWithJoinScriptPayload",
        "2026-12-23T03:19:19.168Z,867.523865,955f5d50,6,Info [DFLog::NetworkClient] Client:Disconnect",
        "2026-12-23T03:19:20.507Z,868.863403,93de1d50,6 [FLog::SessionTransitionFSM] Teleported.",
        "2026-12-23T03:19:20.545Z,868.901489,93de1d50,6 [FLog::Output] ! Joining game '23940f2d' place 8349889591 at 10.0.0.1",
        "2026-12-23T03:19:22.857Z,871.213501,941ebd50,6,Info [DFLog::NetworkClient] Client:Disconnect",
        "2026-12-23T03:19:23.073Z,871.429565,941ebd50,7 [DFLog::MegaReplicatorLogDisconnectCleanUpLog] Destroying MegaReplicator.",
        "2026-12-23T03:19:38.316Z,886.672302,955f5d50,6 [FLog::Output] Server RobloxGitHash: a9eee1b1c513425f",
    ];

    #[test]
    fn playing_client_is_adopted_wherever_its_log_was_cut() {
        let mut misread = 0;
        for cut in 0..=TELEPORT.len() {
            let probe = probe_of(&TELEPORT[cut..]);
            misread += (probe.state == ClientState::Disconnected) as usize;
            assert!(probe.adopt_as().is_some(), "cut at {cut}: {:?}", probe.state);
        }
        // The case that relaunched a healthy client on 2026-12-23.
        assert!(misread > 0, "sequence no longer covers the misread");
    }

    #[test]
    fn ended_session_is_not_adopted() {
        let ended = |line| {
            let mut l = TELEPORT.to_vec();
            l.push(line);
            probe_of(&l).adopt_as()
        };
        // Back to the menu long after the join.
        assert_eq!(ended("2026-12-23T03:30:00.000Z,1500.0,1,6 [FLog::SingleSurfaceApp] setStage: (stage:Native)"), None);
        assert_eq!(ended("2026-12-23T03:30:00.000Z,1500.0,1,6 [FLog::Network] Lost connection with reason : Disconnected"), None);
        // An explicit drop is enough even without the join.
        assert_eq!(probe_of(&["2026-12-23T03:30:00.000Z,1500.0,1,6 [FLog::Network] Lost connection"]).adopt_as(), None);
        assert_eq!(ClientProbe::default().adopt_as(), None, "dead");
        let banned = ClientProbe { state: ClientState::Banned, ..Default::default() };
        assert_eq!(banned.adopt_as(), None);
    }

    /// Every line the parser counts as an error must get past the phone's filter.
    #[test]
    fn the_phone_sends_error_lines_but_not_script_output() {
        use std::io::Write;
        let keep = [
            "Sending disconnect with reason: 267", "Lost connection with reason", "Disconnected from server", "Kicked (Error Code: 267)",
            "Disconnection Notification. Reason: 1", "Teleport failed", "raiseTeleportInitFailedEvent",
            "Connection accepted from 1.1.1.1|5", "Assigned peer id = 5", "1.1.1.1:5. Handshake complete. scid=ab", "Failed to connect to server at 1.1.1.1|5, no response.", "(ID = 17: Connection attempt failed)",
        ];
        let line = |tag: &str, t: &str| format!("2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::{tag}] {t}");
        let mut input: String = keep.iter().map(|t| line("Network", t) + "\n").collect();
        input += &keep.iter().map(|t| line("CreatorOutput", t) + "\n").collect::<String>();
        let prog = format!("$0 !~ /Log::Creator/ && $0 ~ /{}/", super::LOG_MARKERS);
        let mut child = std::process::Command::new("awk").arg(prog).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
        assert_eq!(out.lines().count(), keep.len(), "{out}");
        for l in out.lines() {
            assert!(crate::logscan::parse_line(1.0, l).is_some(), "{l}");
        }
    }

    #[test]
    fn probe_scripts_stay_small_and_watch_markers() {
        for incremental in [true, false] {
            let s = super::probe_script(&["free.nokaA", "free.nokaB"], &["free.nokaB"], incremental);
            assert!(s.len() < 4096, "probe script too long: {}", s.len());
            assert!(s.contains("head -c 1750"));
            assert!(s.contains("raiseTeleportInitFailedEvent"));
            assert!(s.contains("Teleport failed"));
            assert!(s.contains("Joining game"));
            assert!(s.contains("Disconnect"));
            if incremental {
                assert!(s.contains("monke_lc_"));
            } else {
                assert!(!s.contains("monke_lc_"));
            }
        }
    }

    /// Runs the real script with stand-ins for the phone's commands.
    #[test]
    fn no_line_is_lost_when_four_clients_log_at_once() {
        let dir = std::env::temp_dir().join(format!("monke-probe-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let tmp = dir.to_string_lossy().replace('\\', "/");
        let pkgs = ["free.nokaA", "free.nokaB", "free.nokaC", "free.nokaD"];
        let tool = |name: &str, body: &str| std::fs::write(dir.join("bin").join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
        tool("pidof", "case $1 in *A) echo 11;; *B) echo 12;; *C) echo 13;; *D) echo 14;; esac");
        tool("dumpsys", &pkgs.map(|p| format!("echo 'x u0 {p}/com.roblox.client.ActivityNativeMain t1'")).join("; "));
        tool("logcat", "cat \"$FAKE_LOG\"");
        let line = |i: usize| {
            format!("179787829{i}.500  1  2 I Roblox  : 2026-12-21T18:13:50.941Z,25.94{i},43296d50,6 [FLog::Output] ! Joining game '5bc8cee1-ab27-4c3b-894f-1d69b5110af8' place 8304191830 at 10.47.6.80 and more text that is cut off at the end")
        };
        let log = dir.join("log");
        std::fs::write(&log, (1..=7).map(|i| line(i) + "\n").collect::<String>()).unwrap();
        let script = super::probe_script(&pkgs, &pkgs, true).replace("/data/local/tmp", &tmp).replace("$(stat -c %Y /proc/$pid 2>/dev/null)", "0");
        let warm = super::probe_script(&pkgs, &[], true).replace("/data/local/tmp", &tmp).replace("$(stat -c %Y /proc/$pid 2>/dev/null)", "0");
        let mut seen = std::collections::HashMap::<String, usize>::new();
        for round in 0..5 {
            let full = format!("PATH=$(cd '{tmp}/bin' && pwd):$PATH; {}", if round == 0 { &script } else { &warm });
            let out = std::process::Command::new("sh").args(["-c", &full]).env("FAKE_LOG", &log).output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr).to_string();
            let out = String::from_utf8_lossy(&out.stdout).to_string();
            assert!(err.is_empty(), "{err}");
            assert!(out.len() < 1750, "{} bytes", out.len());
            assert!(round > 0 || (out.contains("STATE|free.nokaA|ok") && out.contains("NEW|free.nokaA")), "{out}");
            for l in out.lines().filter(|l| l.starts_with("EV|")) {
                let f: Vec<&str> = l.splitn(4, '|').collect();
                assert!(matches!(crate::logscan::parse_line(1.0, f[3]).map(|e| e.kind), Some(crate::logscan::EventKind::Join { place, .. }) if place == "8304191830"), "{l}");
                *seen.entry(f[1].into()).or_default() += 1;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(pkgs.map(|p| seen.get(p).copied().unwrap_or(0)), [7; 4]);
    }

    #[test]
    fn clients_left_out_of_an_answer_are_asked_again() {
        let all = ["a", "b", "c"].map(String::from);
        let one = |left: &[String]| Ok(left.iter().take(1).map(|p| (p.clone(), ())).collect());
        assert_eq!(super::ask_until_all_answered(&all, one).unwrap().len(), 3);
        // One that never answers does not hang the caller.
        let mut calls = 0;
        let not_c = |left: &[String]| {
            calls += 1;
            Ok(left.iter().filter(|p| *p != "c").map(|p| (p.clone(), ())).collect())
        };
        assert_eq!(super::ask_until_all_answered(&all, not_c).unwrap().len(), 2);
        assert_eq!(calls, 2);
    }

    #[test]
    fn cold_packages_ignore_the_cursor_file() {
        let s = super::probe_script(&["free.nokaA", "free.nokaB"], &["free.nokaA"], true);
        assert!(s.starts_with("COLD=\" free.nokaA \"; SUM=0; "));
        assert!(s.contains(r#"R -t "$CE" || R -d"#), "only new lines");
        assert!(s.contains(r#"case "$COLD" in *" $p "*) CP="";; esac"#));
        // A package with a session view keeps its cursor.
        let warm = super::probe_script(&["free.nokaA"], &[], true);
        assert!(warm.starts_with("COLD=\"  \"; "));
    }

    #[test]
    fn fps_flag_leaves_other_flags_alone() {
        let f = |old: &str, cap| super::flags_with(old, cap, false);
        assert_eq!(f("", 15).unwrap(), r#"{"DFIntTaskSchedulerTargetFps":"15"}"#);
        assert_eq!(f("", 0), None);
        assert_eq!(f(r#"{"DFIntTaskSchedulerTargetFps":"15"}"#, 15), None);
        assert_eq!(f(r#"{"DFIntTaskSchedulerTargetFps":"15"}"#, 0).unwrap(), "{}");
        assert_eq!(f(r#"{"FFlagX":"True","DFIntTaskSchedulerTargetFps":30}"#, 0).unwrap(), r#"{"FFlagX":"True"}"#);
        assert_eq!(f("not json", 15), None);
    }

    #[test]
    fn low_detail_flags_toggle_cleanly() {
        let written = super::flags_with("", 0, true).unwrap();
        let parsed: serde_json::Map<String, super::Value> = serde_json::from_str(&written).unwrap();
        assert_eq!(parsed.len(), super::LOW_DETAIL_FLAGS.len());
        assert_eq!(super::flags_with(&written, 0, true), None);
        let mut map = parsed;
        assert_eq!(super::flags_with(&super::Value::Object(map.clone()).to_string(), 0, false).unwrap(), "{}");
        map.insert("FFlagX".into(), "True".into());
        map.insert("FIntDebugForceMSAASamples".into(), "4".into());
        let left: serde_json::Map<String, super::Value> =
            serde_json::from_str(&super::flags_with(&super::Value::Object(map).to_string(), 0, false).unwrap()).unwrap();
        assert_eq!(left.len(), 2, "{left:?}");
        assert_eq!(left["FIntDebugForceMSAASamples"], "4", "someone's own value stays");
    }

    #[test]
    fn uninstalled_clients_are_told_from_a_failed_look() {
        let ask = |list: &str| {
            let script = format!("pm() {{ printf '{list}'; }}; {}", super::installed_script(&["free.nokaA".into(), "free.noka".into()]).replace("/data/user", "/nowhere"));
            let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
            super::parse_installed(&String::from_utf8_lossy(&out.stdout))
        };
        assert_eq!(ask(""), None);
        assert_eq!(ask("package:other\\n"), None, "not the full list");
        let mut u = super::Uninstalled::default();
        let seen = ask("package:com.monke.tool\\npackage:free.nokaA\\n").unwrap();
        assert_eq!(seen, [("free.nokaA".to_string(), true), ("free.noka".to_string(), false)]);
        u.note(seen.clone());
        assert!(u.gone().is_empty(), "one miss can be an update");
        u.note(seen);
        assert_eq!(u.gone(), ["free.noka"]);
        u.note(vec![("free.noka".into(), true)]);
        assert!(u.gone().is_empty(), "installed again");
    }

    /// Runs the real scripts on a folder that looks like the phone's storage.
    /// Runs the real script with a made-up `pm`.
    #[test]
    fn uninstalling_is_judged_by_the_phones_list() {
        let run = |said: &str, left: &str| {
            let phone = format!(r#"am() {{ :; }}; dumpsys() {{ :; }}; pm() {{ case "$1" in uninstall) [ "$2" = astral.A ] && echo '{said}';; list) printf '{left}';; esac; }}; "#);
            let out = std::process::Command::new("sh").args(["-c", &format!("{phone}{}", super::uninstall_script("astral.A"))]).output().unwrap();
            assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
            super::uninstall_result(&String::from_utf8_lossy(&out.stdout))
        };
        let (gone, there) = ("package:com.monke.tool\\npackage:astral.AB\\n", "package:com.monke.tool\\npackage:astral.A\\n");
        assert_eq!(run("Success", gone), Ok(()));
        assert_eq!(run("Failure [not installed for 0]", gone), Ok(()), "removed by hand before");
        assert_eq!(run("Success", ""), Ok(()));
        assert!(run("Failure [DELETE_FAILED_DEVICE_POLICY_MANAGER]", there).unwrap_err().contains("DEVICE_POLICY_MANAGER"));
        assert!(run("Success", there).unwrap_err().contains("came with this phone"));
        assert!(run("", "").is_err());
        // Someone signed in that Monke doesn't know of yet.
        let dir = std::env::temp_dir().join(format!("monke-signed-{}", std::process::id()));
        let store = dir.join("astral.A/files/appData/LocalStorage");
        std::fs::create_dir_all(&store).unwrap();
        for (text, stays) in [(r#"{"Username":"x","UserId":"123"}"#, true), (r#"{"UserId":77,"a":1}"#, true), (r#"{"UserId":"","a":"1"}"#, false), (r#"{"UserId":"-1"}"#, false)] {
            std::fs::write(store.join("appStorage.json"), text).unwrap();
            let s = super::uninstall_script("astral.A").replace("/data/data", &dir.to_string_lossy().replace('\\', "/"));
            let phone = "am() { :; }; dumpsys() { :; }; pm() { echo Success; }; ";
            let out = std::process::Command::new("sh").args(["-c", &format!("{phone}{s}")]).output().unwrap();
            let out = String::from_utf8_lossy(&out.stdout).into_owned();
            assert_eq!((super::script_failure(&out).is_some(), out.contains("SAID")), (stays, !stays), "{text}: {out}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        let s = super::uninstall_script("astral.A");
        assert!(s.len() < 4096 && s.matches("force-stop").count() == 1);
    }

    #[test]
    fn heartbeat_script_reaches_every_autoexec_folder() {
        let dir = std::env::temp_dir().join(format!("monke-auto-{}", std::process::id()));
        let root = dir.to_string_lossy().replace('\\', "/");
        let run = |script: &str| {
            let script = script.replace("/storage/emulated/0", &format!("{root}/st")).replace("/sdcard/", "/nowhere/").replace("/data/data", &format!("{root}/data"));
            let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let account = |p: &str| crate::model::Account { package: p.into(), ..Default::default() };
        let cfg = crate::model::Config { accounts: vec![account("free.nokaA"), account("free.nokaA"), account("x; reboot")], ..Default::default() };
        let clients = super::client_dirs(&cfg);
        assert_eq!(clients, " /data/data/free.nokaA /storage/emulated/0/Android/data/free.nokaA");
        let find = super::find_autoexec(&clients);
        assert!(super::parse_autoexec("").unwrap_err().contains("did not answer"));
        std::fs::create_dir_all(dir.join("st")).unwrap();
        assert!(super::parse_autoexec(&run(&find)).unwrap_err().contains("cannot see"));
        std::fs::create_dir_all(dir.join("st/Download")).unwrap();
        assert!(super::parse_autoexec(&run(&find)).unwrap_err().contains("(1 folders)"));
        for d in ["Arceus X/Autoexec", "1/2/3/4/5/autoexecute", "It's/auto-exec", "1/2/3/4/5/6/autoexec"] {
            std::fs::create_dir_all(dir.join("st").join(d)).unwrap();
        }
        let dirs = super::parse_autoexec(&run(&find)).unwrap();
        assert_eq!(dirs.len(), 3, "{dirs:?}");
        for d in ["data/free.nokaA/files/x/Autoexec", "data/free.nokaA/cache/autoexec", "data/other.app/autoexec", "st/Android/data/free.nokaA/files/autoexec"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let dirs = super::parse_autoexec(&run(&find)).unwrap();
        assert_eq!(dirs.len(), 5, "{dirs:?}");
        assert!(super::place_script("/f", "/data/data/free.nokaA/files/autoexec").contains("chown"));
        assert!(!super::place_script("/f", "/storage/emulated/0/Delta/autoexec").contains("chown"));
        // The status file is looked for next to them, with any name.
        std::fs::create_dir_all(dir.join("st/It's/Workspace")).unwrap();
        std::fs::write(dir.join("st/It's/Workspace/monke_exec_A.json"), "{}").unwrap();
        let near = run(&super::find_in(&super::homes_of(&dirs), super::NEAR, "-type f -name 'monke_exec_*.json'"));
        assert!(near.trim().ends_with("It's/Workspace/monke_exec_A.json") && near.lines().count() == 1, "{near}");
        let text = super::heartbeat_lua(15);
        let file = format!("{root}/own.lua");
        std::fs::write(&file, &text).unwrap();
        for d in &dirs {
            assert_eq!(run(&super::place_script(&file, d)).trim(), "ok", "{d}");
            assert_eq!(std::fs::read_to_string(format!("{d}/monke_heartbeat.lua")).unwrap(), text);
        }
        assert_eq!(run(&super::place_script(&file, "/storage/emulated/0/gone")).trim(), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Runs the real scripts on a folder that looks like the phone's storage.
    #[test]
    fn heartbeats_are_searched_once_and_then_read_in_place() {
        let dir = std::env::temp_dir().join(format!("monke-beat-{}", std::process::id()));
        let root = dir.to_string_lossy().replace('\\', "/");
        let run = |script: String| {
            let out = std::process::Command::new("sh").args(["-c", &script.replace("/storage/emulated/0", &root)]).output().unwrap();
            assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
            super::parse_heartbeats(&String::from_utf8_lossy(&out.stdout))
        };
        for (folder, user, text) in [
            ("Arceus X/Workspace", "PlayerOne", r#"{"t":99999999990,"counter":3,"place":1,"user":"PlayerOne","job":"j-1","up":0,"err":256}"#),
            ("Other/Workspace", "PlayerOne", r#"{"t":5,"user":"PlayerOne","up":0,"fps":60,"capped":0}"#),
            ("Arceus X/Workspace", "Player_Two", "{\"t\":99999999991,\n\"token\":\"abc\",\"up\":1,\"fps\":15,\"capped\":1}\n"),
            ("Arceus X/Workspace", "Empty", ""),
            ("Android/data/free.nokaA/files/a/b/c/Workspace", "Inside", r#"{"t":99999999992}"#),
            ("Android/data/free.nokaA/cache/a", "Cached", "{}"),
            ("Android/data/other.app/files", "Other", "{}"),
            ("1/2/3/4/5/6", "Deep", "{}"),
            ("1/2/3/4/5/6/7", "TooDeep", "{}"),
        ] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join(format!("monke_exec_{user}.json")), text).unwrap();
        }
        let (map, files) = run(super::heartbeat_script(&Vec::new(), Some(&super::find_in(" /storage/emulated/0 /storage/emulated/0/Android/data/free.nokaA /storage/emulated/0/gone", super::DEEP + 1, "-type f -name 'monke_exec_*.json'"))));
        assert_eq!((map.len(), files.len()), (5, 6), "{files:?}");
        assert_eq!(map["Inside"].t, 99999999992, "in the client's own folder");
        assert_eq!(map["PlayerOne"].t, 99999999990, "the newer of two files");
        assert_eq!((map["Player_Two"].t, map["Player_Two"].token.as_str()), (99999999991, "abc"));
        assert_eq!((map["PlayerOne"].fps, map["Player_Two"].fps), (None, Some((15, true))));
        assert_eq!((map["PlayerOne"].up, map["Player_Two"].up), (Some(false), Some(true)));
        assert_eq!((map["PlayerOne"].err, map["Player_Two"].err), (Some(256), None));
        assert_eq!((map["PlayerOne"].job.as_str(), map["Player_Two"].job.as_str()), ("j-1", ""));
        assert!(map["Empty"].t > 0, "the file's own time");
        let one: super::BeatFiles = files.into_iter().filter(|(u, _)| u == "PlayerOne").collect();
        let script = super::heartbeat_script(&one, None);
        assert!(!script.contains("find "), "{script}");
        let (map, _) = run(script);
        assert_eq!((map.len(), map["PlayerOne"].t), (1, 99999999990));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(run(super::heartbeat_script(&one, None)).0.is_empty(), "the file is gone");
    }

    #[test]
    fn client_scripts_stay_simple() {
        let _turn = crate::screens::TESTS.lock().unwrap_or_else(|e| e.into_inner());
        crate::screens::set("free.nokaA=12:1280x720");
        let scripts = [
            super::kill_script("free.nokaA"),
            super::logout_only_script("free.nokaA"),
            super::kill_all_script(&["free.nokaA".into()]),
            super::launch_sequence("free.nokaA", "123"),
            super::open_signed_out_script("free.nokaA"),
        ];
        crate::screens::set("off");
        for s in &scripts {
            for gone in ["am task", "am start -S", "exit 42"] {
                assert!(!s.contains(gone), "{gone}: {s}");
            }
            assert_eq!(s.matches("force-stop").count(), s.matches("k() {").count(), "one way to close: {s}");
            assert!(s.len() < 4096, "script too long: {}", s.len());
        }
        let launch = &scripts[3];
        assert!(launch.ends_with(r#"am start --display 12 -a android.intent.action.VIEW -n free.nokaA/com.roblox.client.ActivityProtocolLaunch -d "roblox://placeID=123""#), "{launch}");
        assert!(scripts[4].contains("am start --display 12 -a android.intent.action.MAIN"));
        assert!(!super::launch_sequence("free.nokaA", "123").contains("--display"), "no extra screens on this phone");
    }

    /// Printed for a run in a real Lua: `cargo test lua_scripts -- --nocapture`.
    #[test]
    fn lua_scripts_have_their_cap_and_are_not_queued() {
        for lua in [super::heartbeat_lua(15), super::heartbeat_lua(0)] {
            assert!(!lua.contains("MONKE_") && !lua.contains("teleport"));
            println!("\u{1}monke_heartbeat\u{2}{lua}\u{3}");
        }
    }

    /// Runs a script with stand-ins for the phone's commands. `dump` is what
    /// `dumpsys activity activities` says until Monke is started.
    fn phone(script: &str, dump: &str) -> String {
        let dir = std::env::temp_dir().join(format!("monke-close-{}-{}", std::process::id(), dump.len()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dump"), dump).unwrap();
        let at = dir.to_string_lossy().replace('\\', "/");
        let full = format!(
            r#"dumpsys() {{ cat '{at}/dump'; }}; pidof() {{ :; }}; sleep() {{ echo wait >> '{at}/log'; }}; am() {{ echo "$1 $2 $5" >> '{at}/log'; [ $1 = start ] && grep -v ResumedActivity '{at}/dump' > '{at}/new' && mv '{at}/new' '{at}/dump'; true; }}; {script}"#
        );
        let out = std::process::Command::new("sh").args(["-c", &full]).output().unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        log.lines().map(str::trim).collect::<Vec<_>>().join(", ")
    }

    /// The activities of `(screen, package)`; the first one on a screen is resumed.
    fn dump(clients: &[(i32, &str)]) -> String {
        let mut out = String::from("ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)\n");
        let mut last = -1;
        for (screen, pkg) in clients {
            if *screen != last {
                out += &format!("Display #{screen} (activities from top to bottom):\n  ResumedActivity: ActivityRecord{{4 u0 {pkg}/x t1}}\n");
                last = *screen;
            }
            out += &format!("    * Hist #0: ActivityRecord{{2 u0 {pkg}/com.roblox.client.ActivityNativeMain t9}}\n    * Hist #1: ActivityRecord{{3 u0 {pkg}/x t9}}\n");
        }
        out
    }

    #[test]
    fn a_client_on_its_own_screen_is_simply_closed() {
        let kill = super::kill_script("free.nokaA");
        let monke = "com.monke.tool";
        assert_eq!(phone(&kill, &dump(&[(0, monke), (12, "free.nokaA"), (13, "free.nokaB")])), "force-stop free.nokaA");
        assert_eq!(phone(&kill, &dump(&[(0, monke), (13, "free.nokaAB")])), "force-stop free.nokaA", "not open at all");
        // In front of the phone's own screen: closing it there closes all apps.
        let first = "start -f com.monke.tool/.MainActivity, force-stop free.nokaA";
        assert_eq!(phone(&kill, &dump(&[(0, "free.nokaA"), (13, "free.nokaB")])), first);
        assert_eq!(phone(&kill, &dump(&[(0, monke), (0, "free.nokaA")])), first);
        let all = super::kill_all_script(&["free.nokaA".into(), "free.nokaB".into()]);
        assert_eq!(phone(&all, &dump(&[(0, monke), (12, "free.nokaA"), (13, "free.nokaB")])), "force-stop free.nokaA, force-stop free.nokaB");
    }

    #[test]
    fn a_launch_understands_private_server_links() {
        let url = "https://www.roblox.com/games/123/Foo?privateServerLinkCode=abc";
        let join = super::launch_sequence("free.nokaA", url);
        assert!(join.contains("roblox://placeId=123&linkCode=abc"));
        let bad = super::launch_sequence("free.nokaA", "not a link");
        assert!(bad.contains("BAD_TARGET"));
    }

    #[test]
    fn client_scripts_parse_in_sh() {
        let scripts = [
            ("kill", super::kill_script("free.nokaB")),
            ("pids", super::wait_pids_gone_script(&["free.nokaA".into()])),
            ("launch", super::launch_sequence("free.nokaB", "8304191830")),
            ("logout", super::logout_only_script("free.nokaB")),
            ("open_login", super::login_launch_script("free.nokaB")),
            ("open_signed_out", super::open_signed_out_script("free.nokaB")),
            ("close", super::close_clients_script(&["free.nokaA".into(), "free.nokaB".into()])),
            ("probe", super::probe_script(&["free.nokaA", "free.nokaB"], &["free.nokaA"], true)),
            ("probe_tail", super::probe_script(&["free.nokaA"], &[], false)),
        ];
        for (name, s) in &scripts {
            let out = std::process::Command::new("sh")
                .args(["-n", "-c", s])
                .output()
                .expect("run sh -n");
            assert!(
                out.status.success(),
                "{name} has shell syntax error: {}\n---SCRIPT---\n{s}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// With a clock that `sleep` moves on by five seconds.
    #[test]
    fn a_slow_client_is_not_reported_as_not_opened() {
        let clock = std::env::temp_dir().join(format!("monke_clock_{}", std::process::id()));
        let file = clock.display().to_string().replace('\\', "/");
        let run = |says: &str, opens_at: u32| {
            let script = format!(
                r#"T='{file}'; echo 0 > "$T"; A=x/y; am() {{ echo '{says}'; }}; date() {{ cat "$T"; }}; sleep() {{ echo $(($(cat "$T")+5)) > "$T"; }}; pidof() {{ [ $(cat "$T") -ge {opens_at} ] && echo 77; }}; {}; cat "$T""#,
                super::start_launcher_step("free.nokaF", "")
            );
            let out = std::process::Command::new("sh").args(["-c", &script]).output().expect("run sh");
            String::from_utf8_lossy(&out.stdout).trim().replace('\n', " ")
        };
        let starting = "Starting: Intent { cmp=x/y }";
        assert_eq!(run(starting, 0), "0", "open at once, no waiting");
        assert_eq!(run(starting, 30), "30", "slow, but it opened");
        assert_eq!(run(starting, 999), "OPEN_FAILED free.nokaF 45");
        assert_eq!(run("Error: Activity class {x/y} does not exist.", 999), "OPEN_FAILED free.nokaF 10");
        let _ = std::fs::remove_file(clock);
    }

    #[test]
    fn incomplete_client_scripts_are_failures() {
        for (out, word) in [
            ("ALIVE free.nokaB\nCLOSED\n", "free.nokaB is still running"),
            ("LOGIN_KEPT free.nokaA", "could not be removed"),
            ("OPEN_FAILED free.nokaA", "did not open"),
        ] {
            assert!(super::script_failure(out).expect(out).contains(word));
        }
        assert_eq!(super::script_failure("CLOSED\n"), None);
        assert_eq!(super::script_failure("12345\n"), None);
    }

    #[test]
    fn health_probe_script_is_valid() {
        let out = std::process::Command::new("sh")
            .args(["-n", "-c", super::HEALTH_SCRIPT])
            .output()
            .expect("run sh -n");
        assert!(out.status.success());
        let h = super::Health { not_responding: vec!["mCurrentFocus=Window{1 u0 Application Not Responding: free.nokaB}".into()], ..Default::default() };
        assert!(h.is_stuck("free.nokaB") && !h.is_stuck("free.nokaA"));
    }
}
