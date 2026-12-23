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
use std::io::{BufRead, Read};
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
const ROOT_CANDIDATES: [&str; 4] = ["/system/bin/vu", "su", "/system/bin/su", "/mnt/.xu/su"];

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
            None => match self.failures.first() {
                Some((cand, why)) => format!("no root ({cand}: {why})"),
                None => "no root".to_string(),
            },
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
            let out = Command::new(cand).args(["-c", "id"]).output();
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

/// Like [`run_on_this_device`], but a script that reports it could not do its
/// job is an error. The plain runner returns any output as a success, so a
/// blocked close would otherwise be shown as done.
pub fn run_client_action(script: &str) -> Result<String, String> {
    let out = run_on_this_device(script)?;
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
            "BLOCKED_FOREGROUND" => Some(format!("{pkg} stayed on screen, so nothing was closed")),
            "ALIVE" => Some(format!("{pkg} is still running")),
            "LOGIN_KEPT" => Some(format!("the saved login of {pkg} could not be removed")),
            "OPEN_FAILED" => Some(format!("{pkg} did not open")),
            "BAD_TARGET" => Some(format!("{pkg} has no valid place or link")),
            _ => None,
        }
    })
}

/// Close every given client and make sure none is left. Monke is brought to
/// the front first, so the focused app is never the one being closed.
pub fn close_clients(cfg: &Config, pad_code: &str, packages: &[String]) -> Result<(), String> {
    let script = close_clients_script(packages);
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(700));
        }
        match run_script(cfg, pad_code, &script) {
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
        r#"{}; {}; {}; for p in {}; do [ -n "$(pidof $p)" ] && echo "ALIVE $p"; done; echo CLOSED"#,
        monke_foreground_script(),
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
        let mut child = match Command::new(shell)
            .args(["-c", script])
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
const STORAGE_SCAN: &str = r#"for f in /data/data/*/files/appData/LocalStorage/appStorage.json /data/user/*/*/files/appData/LocalStorage/appStorage.json; do [ -f "$f" ] || continue; u=$(tr , "\n" < "$f" | grep -E '"Username"[[:space:]]*:' | head -n1 | cut -d: -f2- | tr -d '"'); i=$(tr , "\n" < "$f" | grep -E '"UserId"[[:space:]]*:' | head -n1 | cut -d: -f2- | tr -d '"'); echo "APP|$f|$u|$i"; done"#;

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
const LOG_MARKERS: &str = concat!(
    r"! Joining game|setStage: \(stage:|Server RobloxGitHash|doTeleport",
    r"|finishTeleportWithJoinScriptPayload|Teleported\.|Teleporting to",
    r"|teleportPlaceId|Client:Disconnect|Destroying MegaReplicator",
    r"|Time to disconnect replication data|disconnect with reason",
    r"|Error Code:|Kicked|Lost connection|Connection lost|Disconnected from",
    r"|Disconnection Notification|[Bb]anned|Detected application backgrounding",
    r"|nativeAppBridgeV2LeaveGame|endGameInBackground",
    r"|raiseTeleportInitFailedEvent|Teleport failed|Teleport init failed",
);

/// One shell round trip: pid + activity record, then Roblox logcat lines that
/// match a marker. `incremental` reads only lines after the per-package cursor
/// (the engine's poll loop); otherwise the newest markers in the buffer are
/// returned (one-off UI queries). `cold` packages have no session view in
/// this engine process yet (fresh start, process restart, APK update): their
/// cursor file is ignored and the scan starts at the client's process start,
/// so a client that joined before this engine existed is still seen in game.
/// Output is capped well under the transport's 2000-char limit; never echoes
/// a marker word (the shell's own stdout lands in logcat under another tag).
fn probe_script(pkgs: &[&str], cold: &[&str], incremental: bool) -> String {
    let mut script = format!("COLD=\" {} \"; ", cold.join(" "));
    script.push_str(
        "if [ ! -s /data/local/tmp/.monke_act ] || [ $(( $(date +%s) - $(stat -c %Y /data/local/tmp/.monke_act 2>/dev/null || echo 0) )) -gt 2 ]; then if mkdir /data/local/tmp/.monke_act.lock 2>/dev/null; then T=/data/local/tmp/.monke_act.$$; dumpsys activity activities > $T 2>/dev/null && mv $T /data/local/tmp/.monke_act; rmdir /data/local/tmp/.monke_act.lock 2>/dev/null; else sleep 1; fi; fi; for p in ",
    );
    script.push_str(&pkgs.join(" "));
    script.push_str(
        r#"; do pid=$(pidof $p | head -1); if [ -z "$pid" ]; then echo "STATE|$p|dead"; continue; fi; grep -q "$p/" /data/local/tmp/.monke_act 2>/dev/null || { echo "STATE|$p|dead"; continue; }; echo "STATE|$p|ok"; A=$(grep -oE "u0 $p/[A-Za-z0-9_.]+" /data/local/tmp/.monke_act | head -1 | cut -d' ' -f2); echo "ACT|$p|$A"; "#,
    );
    if incremental {
        script.push_str(
            r#"C=/data/local/tmp/monke_lc_$p; W=/data/local/tmp/monke_lc_new_$p; CP=$(cut -d' ' -f1 $C 2>/dev/null); CE=$(cut -d' ' -f2 $C 2>/dev/null); case "$COLD" in *" $p "*) CP="";; esac; if [ "$CP" != "$pid" ]; then echo "NEW|$p"; CE=$(stat -c %Y /proc/$pid 2>/dev/null); fi; logcat -d -v epoch -s Roblox --pid=$pid 2>/dev/null | awk -v c="$CE" -v w="$W" -v p="$p" '$1+0>c { t=$1; last=t; sub(/^[ 	]*[0-9.]+ +[0-9]+ +[0-9]+ +[A-Z] +[A-Za-z0-9_.]+ *: ?/, ""); if ($0 ~ /"#,
        );
    } else {
        script.push_str(
            r#"logcat -d -v epoch -s Roblox --pid=$pid 2>/dev/null | awk -v p="$p" '{ t=$1; sub(/^[ 	]*[0-9.]+ +[0-9]+ +[0-9]+ +[A-Z] +[A-Za-z0-9_.]+ *: ?/, ""); if ($0 ~ /"#,
        );
    }
    script.push_str(LOG_MARKERS);
    if incremental {
        script.push_str(
            r#"/) print "EV|" p "|" t "|" substr($0,1,170) } END { if (last != "") print last > w }' | tail -n 7; [ -s $W ] && echo "$pid $(cat $W)" > $C && rm -f $W; "#,
        );
    } else {
        script.push_str(
            r#"/) print "EV|" p "|" t "|" substr($0,1,170) }' | tail -n 7; "#,
        );
    }
    script.push_str("done | head -c 1750");
    script
}

fn now_epoch() -> f64 {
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
    let mut views = std::collections::HashMap::new();
    probe_round(cfg, pad_code, packages, &mut views, false)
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

pub fn monke_foreground(cfg: &Config, pad_code: &str) -> bool {
    let script = r#"dumpsys activity activities 2>/dev/null | grep -e mResumedActivity -e ResumedActivity: | head -1 | grep -q com.monke.tool && echo yes || echo no"#;
    run_script(cfg, pad_code, script)
        .map(|o| o.contains("yes"))
        .unwrap_or(false)
}

/// Shell snippet: parse the focused window into `$FG` (`pkg/activity`, or "").
/// `dumpsys window` `mCurrentFocus` is the single focus source.
const FG_DETECT: &str = r#"FG=$(dumpsys window 2>/dev/null | grep -m1 mCurrentFocus | sed 's/.*Window{[^ ]* *[^ ]* *//;s/}.*//'); case "$FG" in */*) ;; *) FG="";; esac"#;
const FG_REFRESH: &str = r#"FG=$(dumpsys window 2>/dev/null | grep -m1 mCurrentFocus | sed 's/.*Window{[^ ]* *[^ ]* *//;s/}.*//')"#;

/// Resume an existing task without starting a new session: the activity
/// component comes from `dumpsys activity activities`, then
/// `am start -f 0x10020000 -n <pkg>/<activity>` (`NEW_TASK |
/// RESET_TASK_IF_NEEDED` brings the existing task to the front).
fn resume_script(pkg: &str) -> String {
    let pkg = pkg.trim();
    format!(
        r#"A=$(dumpsys activity activities 2>/dev/null | grep -oE "u0 {pkg}/[A-Za-z0-9_.]+" | head -1 | cut -d' ' -f2); case "$A" in ""|*/ActivityProtocolLaunch) ;; *) am start -f 0x10020000 -n "$A" >/dev/null 2>&1 ;; esac"#
    )
}

/// Fixed 2x2 quadrant slots for AppCloner floating windows (content rects).
/// Slot order: top-left, top-right, bottom-left, bottom-right.
pub fn window_slot_rects() -> [(i32, i32, i32, i32); 4] {
    let (w, h) = (1600, 900);
    // Tight 2x2 grid: no horizontal gap/margins. Each row leaves a header
    // strip above its content (row 1 under the status bar, row 2 between rows).
    let hdr = ((h as f64) * 40.0 / 900.0).round() as i32;
    let cw = w / 2;
    let (x1, x2) = (0, cw);
    let (x3, x4) = (x2, w);
    let y1 = hdr * 2;
    let y2 = h / 2 + hdr / 2;
    let y3 = y2 + hdr;
    let y4 = h;
    [
        (x1, y1, x2, y2),
        (x3, y1, x4, y2),
        (x1, y3, x2, y4),
        (x3, y3, x4, y4),
    ]
}

/// Shell script that writes each package's AppCloner window prefs to its slot
/// (top-left, top-right, bottom-left, bottom-right). Preserves file owner/mode.
pub fn layout_window_script(packages: &[String]) -> String {
    let mut pkgs: Vec<String> = Vec::new();
    for p in packages {
        let p = p.trim().to_string();
        if !p.is_empty() && !pkgs.contains(&p) {
            pkgs.push(p);
        }
    }
    pkgs.sort();
    pkgs.truncate(4);
    if pkgs.is_empty() {
        return "true".to_string();
    }
    let rects = window_slot_rects();
    let mut s = String::new();
    for (i, p) in pkgs.iter().enumerate() {
        let (l, t, r, b) = rects[i % 4];
        s.push_str(&format!(
            r#"F=/data/data/{p}/shared_prefs/{p}_preferences.xml; if [ -f "$F" ]; then U=$(stat -c %u "$F"); G=$(stat -c %g "$F"); M=$(stat -c %a "$F"); sed -i 's/name="app_cloner_current_window_left" value="[0-9]*"/name="app_cloner_current_window_left" value="{l}"/; s/name="app_cloner_current_window_right" value="[0-9]*"/name="app_cloner_current_window_right" value="{r}"/; s/name="app_cloner_current_window_top" value="[0-9]*"/name="app_cloner_current_window_top" value="{t}"/; s/name="app_cloner_current_window_bottom" value="[0-9]*"/name="app_cloner_current_window_bottom" value="{b}"/; s/name="app_cloner_original_window_left" value="[0-9]*"/name="app_cloner_original_window_left" value="{l}"/; s/name="app_cloner_original_window_right" value="[0-9]*"/name="app_cloner_original_window_right" value="{r}"/; s/name="app_cloner_original_window_top" value="[0-9]*"/name="app_cloner_original_window_top" value="{t}"/; s/name="app_cloner_original_window_bottom" value="[0-9]*"/name="app_cloner_original_window_bottom" value="{b}"/' "$F"; chown $U:$G "$F" 2>/dev/null; chmod $M "$F" 2>/dev/null; fi; "#
        ));
    }
    s.push_str("true");
    s
}

/// Write the grid slot prefs for all active configured packages on `pad`.
/// Takes effect on each client's next launch/restart.
pub fn apply_window_layout(cfg: &Config, pad_code: &str) {
    let mut pkgs: Vec<String> = cfg
        .accounts
        .iter()
        .filter(|a| cfg.effective_pad(a) == pad_code)
        .map(|a| a.package_or_default().trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    pkgs.sort();
    pkgs.dedup();
    if pkgs.is_empty() {
        return;
    }
    let script = layout_window_script(&pkgs);
    let _ = run_script(cfg, pad_code, &script);
}

/// Current resumed component (e.g. free.nokaA/com.roblox...), or "".
pub fn foreground_component(cfg: &Config, pad_code: &str) -> String {
    let script = format!(r#"{FG_DETECT}; echo "$FG""#);
    run_script(cfg, pad_code, &script)
        .map(|o| o.trim().to_string())
        .unwrap_or_default()
}

/// Resumed component plus every package whose task is `visible=true` in
/// `am stack list`. Floating/freeform clients stay visible even when another
/// app is resumed, so visibility is the real "on screen" signal.
pub fn foreground_state(cfg: &Config, pad_code: &str) -> (String, Vec<String>) {
    let script = format!(r#"{FG_DETECT}; echo "FG $FG"; am stack list 2>/dev/null | sed -n 's/.*taskId=[0-9]*: \([^/]*\)\/.*visible=true.*/\1/p' | sort -u | tr '\n' ' ' | sed 's/^/VIS /'"#);
    let out = run_script(cfg, pad_code, &script).unwrap_or_default();
    let mut fg = String::new();
    let mut visible = Vec::new();
    for line in out.lines() {
        if let Some(v) = line.strip_prefix("FG ") {
            fg = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("VIS ") {
            for p in v.split_whitespace() {
                visible.push(p.to_string());
            }
        }
    }
    (fg, visible)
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
    /// Focused component (`pkg/activity`), empty when unknown.
    pub focus: String,
    /// Raw `mCurrentFocus` line (for Not Responding / package matching).
    pub focus_line: String,
    pub not_responding: bool,
    pub awake: bool,
    pub mem_available_kb: u64,
    pub mem_total_kb: u64,
}

impl Health {
    pub fn mem_used_pct(&self) -> f32 {
        if self.mem_total_kb == 0 {
            0.0
        } else {
            100.0 * (1.0 - self.mem_available_kb as f32 / self.mem_total_kb as f32)
        }
    }
}

fn focus_component(line: &str) -> String {
    let Some(pos) = line.find("u0 ") else {
        return String::new();
    };
    let token: String = line[pos + 3..]
        .chars()
        .take_while(|c| *c != '}' && *c != ' ')
        .collect();
    if token.contains('/') {
        token
    } else {
        String::new()
    }
}

/// Focus window, wakefulness and memory in one round trip.
const HEALTH_SCRIPT: &str = concat!(
    "echo \"FOCUS $(dumpsys window 2>/dev/null | grep -m1 mCurrentFocus)\"; ",
    "echo \"WAKE $(dumpsys power 2>/dev/null | grep -m1 mWakefulness)\"; ",
    "echo \"MEM $(grep -E 'MemTotal|MemAvailable' /proc/meminfo | tr '\n' ' ')\"",
);

pub fn health_probe(cfg: &Config, pad_code: &str) -> Health {
    let out = run_script(cfg, pad_code, HEALTH_SCRIPT).unwrap_or_default();
    let mut health = Health::default();
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("FOCUS ") {
            health.focus_line = rest.trim().to_string();
            health.not_responding = rest.contains("Not Responding");
            health.focus = focus_component(rest);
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

/// Resume a client's existing task (backgrounded / focus lost) without
/// restarting its game session.
pub fn resume_client(cfg: &Config, pad_code: &str, package: &str) {
    let _ = run_script(cfg, pad_code, &resume_script(package));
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
    let (tx, rx) = std::sync::mpsc::channel();
    if cfg.device_mode != DeviceMode::LocalShell {
        return rx;
    }
    std::thread::spawn(move || {
        let shell = root_shell();
        let Ok(mut child) = Command::new(shell)
            .args(["-c", "logcat -v epoch -s Roblox"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        for line in std::io::BufReader::new(stdout).lines() {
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
            if is_event && tx.send(()).is_err() {
                break;
            }
        }
        let _ = child.kill();
    });
    rx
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
local function beat()
  local Players = game:GetService("Players")
  repeat
    task.wait(0.5)
  until game:IsLoaded() and Players.LocalPlayer ~= nil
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
        local data = string.format(
          '{"t":%d,"counter":%d,"place":%d,"user":"%s","job":"%s"}',
          os.time(), counter, place, user, job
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

/// Find autoexec folders of executors on this phone (any executor - the
/// folder name differs between Arceus, Delta, Hydrogen, ...).
pub fn detect_autoexec_dirs(cfg: &Config, pad_code: &str) -> Vec<String> {
    // /sdcard is a symlink and `find` does not follow it, so scan the real
    // mount; /sdcard is only a fallback for odd devices.
    let script = r#"find /storage/emulated/0 /sdcard -maxdepth 3 -type d 2>/dev/null | grep -iE "/(autoexec|autoexecute|auto_exec|auto-exec)$""#;
    let out = run_script(cfg, pad_code, script).unwrap_or_default();
    let mut dirs: Vec<String> = out
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| {
            let l = l.trim();
            !l.is_empty() && (l.starts_with("/storage/emulated/0") || l.starts_with("/sdcard"))
        })
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Drop the heartbeat script into every autoexec folder found.
pub fn install_heartbeat_script(cfg: &Config, pad_code: &str) -> usize {
    let dirs = detect_autoexec_dirs(cfg, pad_code);
    let mut installed = 0;
    for d in &dirs {
        let script = format!(
            "echo {} | base64 -d > \"{}/monke_heartbeat.lua\" 2>/dev/null && echo ok",
            b64(HEARTBEAT_LUA),
            d
        );
        if run_script(cfg, pad_code, &script)
            .map(|o| o.contains("ok"))
            .unwrap_or(false)
        {
            installed += 1;
        }
    }
    installed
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
}

/// Delete the old heartbeat file(s) before arming a new executor check.
/// Because the Lua loop rewrites the file every 2s while in game, a missing
/// file after the join timeout means the executor did not inject.
pub fn clear_heartbeats(cfg: &Config, pad_code: &str, users: &[String]) {
    if users.is_empty() {
        return;
    }
    let mut script = String::new();
    for u in users {
        let u = u.trim().replace(['\'', '/', ' '], "");
        if u.is_empty() {
            continue;
        }
        script.push_str(&format!(
            "find /storage/emulated/0 /sdcard -maxdepth 5 -type f -name 'monke_exec_{u}.json' 2>/dev/null | while read f; do rm -f \"$f\" 2>/dev/null; done; "
        ));
    }
    if !script.is_empty() {
        let _ = run_script(cfg, pad_code, &script);
    }
}

/// Read `monke_exec_<user>.json` from every executor workspace on the phone.
/// Returns user -> stamped heartbeat (timestamp + join token).
pub fn read_heartbeats(
    cfg: &Config,
    pad_code: &str,
    users: &[String],
) -> std::collections::HashMap<String, Heartbeat> {
    let mut map = std::collections::HashMap::new();
    if users.is_empty() {
        return map;
    }
    let mut script = String::new();
    for u in users {
        let u = u.trim().replace('\'', "");
        if u.is_empty() {
            continue;
        }
        script.push_str(&format!(
            "find /storage/emulated/0 /sdcard -maxdepth 5 -type f -name 'monke_exec_{u}.json' 2>/dev/null | head -5 | while read f; do M=$(stat -c %Y \"$f\" 2>/dev/null); [ -n \"$M\" ] || continue; echo \"HB {u} $M $(cat \"$f\" 2>/dev/null)\"; done; "
        ));
    }
    let out = run_script(cfg, pad_code, &script).unwrap_or_default();
    for line in out.lines() {
        let Some(rest) = line.strip_prefix("HB ") else {
            continue;
        };
        let mut parts = rest.splitn(3, ' ');
        let Some(user) = parts.next() else { continue };
        let mtime: i64 = parts.next().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        let json = parts.next().unwrap_or("");
        let mut t = mtime;
        if let Some(idx) = json.find("\"t\":") {
            let tail = &json[idx + 4..];
            let num: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = num.parse::<i64>() {
                if v > t {
                    t = v;
                }
            }
        }
        let mut token = String::new();
        if let Some(idx) = json.find("\"token\":") {
            let tail = &json[idx + 8..];
            if let Some(q1) = tail.find('"') {
                let after = &tail[q1 + 1..];
                if let Some(q2) = after.find('"') {
                    token = after[..q2].to_string();
                }
            }
        }
        if t > 0 || !token.is_empty() {
            let entry = map.entry(user.to_string()).or_insert_with(Heartbeat::default);
            if t >= entry.t || entry.token.is_empty() {
                entry.t = t.max(entry.t);
                if !token.is_empty() {
                    entry.token = token;
                }
            }
        }
    }
    map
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
/// Kill every process of a client package by name (pkill), anchored so it
/// cannot match the shell running it.
/// Stop one client cleanly: switch away through the foreground guard, verify
/// it is no longer resumed, then `am force-stop` it. force-stop clears the
/// task and AppCloner services in one atomic step (no stale dead task for the
/// next deep link to collide with, and no PersistentAppService ghost respawn).
pub fn kill_script(cfg: &Config, package: &str) -> String {
    let pkg = package.trim();
    format!(
        r#"{}; {FG_REFRESH}; case "$FG" in {pkg}/*) echo "BLOCKED_FOREGROUND {pkg}"; exit 42 ;; esac; am force-stop {pkg} >/dev/null 2>&1; true"#,
        switch_off_script(cfg, pkg)
    )
}

/// Log out one client and relaunch it to Roblox's login page.
/// Safe order: foreground guard → force-stop → delete WebView auth cookies
/// (+ appStorage so Monke stops seeing the old signed-in account) → start the
/// package's launcher activity (NOT the place deep link) so it lands on login.
pub fn logout_only_script(cfg: &Config, package: &str) -> String {
    let pkg = package.trim();
    let stop = kill_script(cfg, pkg);
    let wait = wait_dead_task_script(pkg);
    format!(
        r#"{stop}; {wait}; rm -f /data/data/{pkg}/app_webview/Default/Cookies /data/data/{pkg}/app_webview/Default/Cookies-journal /data/data/{pkg}/files/appData/LocalStorage/appStorage.json; am force-stop {pkg} >/dev/null 2>&1; [ -e /data/data/{pkg}/app_webview/Default/Cookies ] && echo "LOGIN_KEPT {pkg}"; true"#
    )
}

/// Open a logged-out client the way its launcher icon does, so it lands on
/// Roblox's sign-up / log-in page (the place deep link would not). The clones
/// use `LauncherAliasMain`, the plain Roblox app another activity, so the
/// phone is asked which one it is.
pub fn login_launch_script(package: &str) -> String {
    let pkg = package.trim();
    format!(
        r#"A=$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER {pkg} 2>/dev/null | tail -1); case "$A" in {pkg}/*) ;; *) A={pkg}/com.roblox.client.startup.LauncherAliasMain ;; esac; am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n "$A" >/dev/null 2>&1; i=0; while [ $i -lt 50 ]; do [ -n "$(pidof {pkg})" ] && break; sleep 0.2; i=$((i+1)); done; [ -z "$(pidof {pkg})" ] && echo "OPEN_FAILED {pkg}"; true"#
    )
}


/// Raw kill-all command for a list of packages.
pub fn kill_all_script(packages: &[String]) -> String {
    let list: Vec<String> = packages
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let mut out = String::new();
    for p in &list {
        // All kill-all callers foreground Monke first; force-stop the
        // background clients cleanly (removes tasks + blocks AppCloner ghosts).
        out.push_str(&format!("am force-stop {p} >/dev/null 2>&1; "));
    }
    out.push_str("true");
    out
}

/// BootReceiver / foreground: bring Monke to the front without a new task.
pub fn open_monke_script() -> String {
    "am start -f 0x10020000 -n com.monke.tool/.MainActivity >/dev/null 2>&1; sleep 1; true"
        .to_string()
}

/// Bring the Monke app to the foreground by resuming its existing task.
/// Refuses to continue (exit 42) when another app still owns the focus.
pub fn monke_foreground_script() -> String {
    let mut s = String::from(FG_DETECT);
    s.push_str(
        r#"; case "$FG" in com.monke.tool/*) ;; *) am start -f 0x10020000 -n com.monke.tool/.MainActivity >/dev/null 2>&1; i=0; while [ $i -lt 15 ]; do "#,
    );
    s.push_str(FG_REFRESH);
    s.push_str(
        r#"; case "$FG" in com.monke.tool/*) break;; esac; sleep 0.2; i=$((i+1)); done; "#,
    );
    s.push_str(
        r#"case "$FG" in com.monke.tool/*|com.android.mxLauncher3/*|*/.FallbackHome|*com.android.launcher3.Launcher*) ;; *) echo "BLOCKED_FOREGROUND monke"; exit 42 ;; esac ;; esac"#,
    );
    s
}

/// Foreground guard: if the target package is focused, resume the next
/// configured client (or Monke) through `am start -f 0x10020000`, wait 3
/// seconds, and let the caller kill the target. Prints BLOCKED_FOREGROUND and
/// exits 42 when the target still owns the focus.
pub fn switch_off_script(cfg: &Config, package: &str) -> String {
    let pkg = package.trim();
    let mut packages: Vec<String> = Vec::new();
    for a in &cfg.accounts {
        let p = a.package_or_default().trim().to_string();
        if !p.is_empty() && !packages.contains(&p) {
            packages.push(p);
        }
    }
    let mut ordered: Vec<String> = Vec::new();
    if let Some(pos) = packages.iter().position(|p| p == pkg) {
        let n = packages.len();
        for step in 1..n {
            ordered.push(packages[(pos + step) % n].clone());
        }
    } else {
        for p in &packages {
            if p != pkg {
                ordered.push(p.clone());
            }
        }
    }
    let mut s = String::from(FG_DETECT);
    s.push_str(&format!(r#"; case "$FG" in {pkg}/*) "#));
    if !ordered.is_empty() {
        s.push_str(&format!(
            r#"for c in {}; do A=$(dumpsys activity activities 2>/dev/null | grep -oE "u0 $c/[A-Za-z0-9_.]+" | head -1 | cut -d' ' -f2); case "$A" in ""|*/ActivityProtocolLaunch) continue;; esac; am start -f 0x10020000 -n "$A" >/dev/null 2>&1; i=0; while [ $i -lt 15 ]; do "#,
            ordered.join(" ")
        ));
        s.push_str(FG_REFRESH);
        s.push_str(r#"; case "$FG" in "#);
        s.push_str(pkg);
        s.push_str(r#"/*) sleep 0.2; i=$((i+1));; *) break;; esac; done; case "$FG" in "#);
        s.push_str(pkg);
        s.push_str(r#"/*) ;; *) break;; esac; done; "#);
    }
    s.push_str(r#"case "$FG" in "#);
    s.push_str(pkg);
    s.push_str(r#"/*) am start -f 0x10020000 -n com.monke.tool/.MainActivity >/dev/null 2>&1; i=0; while [ $i -lt 15 ]; do "#);
    s.push_str(FG_REFRESH);
    s.push_str(r#"; case "$FG" in "#);
    s.push_str(pkg);
    s.push_str(r#"/*) sleep 0.2; i=$((i+1));; *) break;; esac; done;; esac; "#);
    s.push_str(FG_REFRESH);
    s.push_str(r#"; case "$FG" in "#);
    s.push_str(pkg);
    s.push_str(r#"/*) echo "BLOCKED_FOREGROUND "#);
    s.push_str(pkg);
    s.push_str(r#""; exit 42 ;; esac ;; esac"#);
    s
}

/// After killing a client, wait for Android to finish removing its dead task
/// before sending the deep link. Starting the deep link while the old task's
/// `proc died without state saved` cleanup is still in flight makes ActivityManager
/// reuse the dying task ("bringingFoundTaskToFront"), then remove it — the
/// launch is lost and only AppCloner's PersistentAppService process survives.
fn wait_dead_task_script(package: &str) -> String {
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

/// Bring the freshly launched deep link to the front when another app is
/// still focused: `am start` creates the task in the background then. The
/// VIEW deep link is re-sent with `-f 0x10020000` (never a bare component
/// start: ActivityProtocolLaunch needs its data URI).
fn focus_after(pkg: &str, link: &str) -> String {
    format!(
        r#"i=0; while [ $i -lt 10 ]; do {FG_REFRESH}; case "$FG" in {pkg}/*) break;; esac; sleep 0.2; i=$((i+1)); done; case "$FG" in {pkg}/*) ;; *) am start -f 0x10020000 -a android.intent.action.VIEW -n {pkg}/{act} -d "{link}" >/dev/null 2>&1 ;; esac"#,
        act = crate::model::ROBLOX_ACTIVITY
    )
}

/// Join command:
/// `am start -a android.intent.action.VIEW -n <pkg>/<activity> -d <deep link>`.
/// `server` accepts a place id, a roblox:// link, a private-server link or a
/// share link (see `model::parse_target`). `force_stop=true` kills the target
/// safely first (restart/rejoin).
pub fn join_command(cfg: &Config, package: &str, server: &str, force_stop: bool) -> String {
    let pkg = package.trim();
    let target = format!("{pkg}/{}", crate::model::ROBLOX_ACTIVITY);
    let link = crate::model::parse_target(server);
    if link.is_empty() {
        return format!("echo \"BAD_TARGET {pkg}\"; false");
    }
    let data = format!("\"{link}\"");
    let focus = focus_after(pkg, &link);
    if force_stop {
        // Restart: switch away + force-stop the target so its task/services are
        // gone, wait for task cleanup, then open the deep link.
        let stop = kill_script(cfg, pkg);
        let wait = wait_dead_task_script(pkg);
        format!(
            "{stop}; {wait}; am start -a android.intent.action.VIEW -n {target} -d {data}; {focus}"
        )
    } else {
        // Cold launch joins directly with the deep link.
        format!("am start -a android.intent.action.VIEW -n {target} -d {data}; {focus}")
    }
}

/// Safe initial launch: if the target is foreground switch away, kill it,
/// wait for its dead task to be removed, then open the deep link directly.
/// No MAIN/ActivityNativeMain step.
pub fn launch_sequence(cfg: &Config, package: &str, server: &str) -> String {
    let pkg = package.trim();
    format!(
        "{}; {}; {}",
        kill_script(cfg, pkg),
        wait_dead_task_script(pkg),
        join_command(cfg, pkg, server, false)
    )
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
    use super::{ClientProbe, ClientState};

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

    #[test]
    fn cold_packages_ignore_the_cursor_file() {
        let s = super::probe_script(&["free.nokaA", "free.nokaB"], &["free.nokaA"], true);
        assert!(s.starts_with("COLD=\" free.nokaA \"; "));
        assert!(s.contains(r#"case "$COLD" in *" $p "*) CP="";; esac"#));
        // A package with a session view keeps its cursor.
        let warm = super::probe_script(&["free.nokaA"], &[], true);
        assert!(warm.starts_with("COLD=\"  \"; "));
    }

    fn cfg_with(accounts: &[(&str, &str)]) -> crate::model::Config {
        let accs: Vec<crate::model::Account> = accounts
            .iter()
            .map(|(u, p)| crate::model::Account {
                username: u.to_string(),
                user_id: String::new(),
                package: p.to_string(),
                ..Default::default()
            })
            .collect();
        let mut cfg: crate::model::Config = serde_json::from_str("{}").unwrap();
        cfg.accounts = accs;
        cfg
    }

    #[test]
    fn window_layout_slots_cover_quadrants_and_write_prefs() {
        let r = super::window_slot_rects();
        assert_eq!(r[0], (0, 80, 800, 470));
        assert_eq!(r[1], (800, 80, 1600, 470));
        assert_eq!(r[2], (0, 510, 800, 900));
        assert_eq!(r[3], (800, 510, 1600, 900));
        let script =
            super::layout_window_script(&["free.nokaB".into(), "free.nokaA".into()]);
        assert!(script.contains("app_cloner_current_window_left\" value=\"0\""));
        assert!(script.contains("app_cloner_current_window_left\" value=\"800\""));
        assert!(script.contains("chown $U:$G"));
        assert!(script.contains("free.nokaA_preferences.xml"));
    }

    #[test]
    fn foreground_scripts_resume_existing_tasks() {
        let cfg = cfg_with(&[("a", "free.nokaA"), ("b", "free.nokaB")]);
        let scripts = [
            super::kill_script(&cfg, "free.nokaA"),
            super::switch_off_script(&cfg, "free.nokaA"),
            super::monke_foreground_script(),
            super::join_command(&cfg, "free.nokaA", "123", false),
            super::join_command(&cfg, "free.nokaA", "123", true),
        ];
        for s in &scripts {
            assert!(!s.contains("am task focus"), "task focus removed: {s}");
            assert!(!s.contains("task lock"), "task lock must be gone: {s}");
            assert!(!s.contains("no_show_until"));
            assert!(!s.contains("exit 0"));
            assert_eq!(
                s.matches("case ").count(),
                s.matches("esac").count(),
                "unbalanced case/esac: {s}"
            );
            assert!(s.len() < 4096, "script too long: {}", s.len());
        }
        let sw = super::switch_off_script(&cfg, "free.nokaA");
        assert!(sw.contains("-f 0x10020000"));
        assert!(sw.contains("for c in free.nokaB"));
        assert!(sw.contains("sleep 0.2"));
        assert!(!sw.contains("sleep 3"));
        assert!(sw.contains("BLOCKED_FOREGROUND free.nokaA"));
        assert!(sw.contains("exit 42"));
        let kill = super::kill_script(&cfg, "free.nokaA");
        assert!(kill.contains("am force-stop free.nokaA"));
        let mfg = super::monke_foreground_script();
        assert!(mfg.contains("-f 0x10020000"));
        assert!(mfg.contains(".MainActivity"));
        let join = super::join_command(&cfg, "free.nokaA", "123", false);
        assert!(join.contains("roblox://placeID=123"));
        assert!(!join.contains("sleep 1;"));
        assert!(join.contains("ActivityProtocolLaunch"));
        let cfg4 = cfg_with(&[
            ("a", "free.nokaA"),
            ("b", "free.nokaB"),
            ("c", "free.nokaC"),
            ("d", "free.nokaD"),
        ]);
        assert!(super::switch_off_script(&cfg4, "free.nokaA").len() < 4096);
        assert!(super::kill_script(&cfg4, "free.nokaA").len() < 4096);
    }

    #[test]
    fn join_command_understands_private_server_links() {
        let cfg = cfg_with(&[("a", "free.nokaA")]);
        let url = "https://www.roblox.com/games/123/Foo?privateServerLinkCode=abc";
        let join = super::join_command(&cfg, "free.nokaA", url, false);
        assert!(join.contains("roblox://placeId=123&linkCode=abc"));
        let bad = super::join_command(&cfg, "free.nokaA", "not a link", false);
        assert!(bad.contains("BAD_TARGET"));
    }

    #[test]
    fn foreground_scripts_parse_in_sh() {
        let cfg = cfg_with(&[
            ("a", "free.nokaA"),
            ("b", "free.nokaB"),
            ("c", "free.nokaC"),
            ("d", "free.nokaD"),
        ]);
        let scripts = [
            ("kill", super::kill_script(&cfg, "free.nokaB")),
            ("switch", super::switch_off_script(&cfg, "free.nokaB")),
            ("monke_fg", super::monke_foreground_script()),
            ("restart", super::join_command(&cfg, "free.nokaB", "8304191830", true)),
            ("launch", super::launch_sequence(&cfg, "free.nokaB", "8304191830")),
            ("logout", super::logout_only_script(&cfg, "free.nokaB")),
            ("open_login", super::login_launch_script("free.nokaB")),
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

    #[test]
    fn blocked_or_incomplete_client_scripts_are_failures() {
        for (out, word) in [
            ("BLOCKED_FOREGROUND free.nokaA\n", "free.nokaA stayed on screen"),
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
    fn close_foregrounds_monke_before_any_force_stop() {
        let s = super::close_clients_script(&["free.nokaA".into(), "free.nokaB".into()]);
        let fg = s.find("BLOCKED_FOREGROUND monke").unwrap();
        assert!(fg < s.find("am force-stop free.nokaA").unwrap());
        assert!(s.contains("am force-stop free.nokaB"));
        assert!(s.len() < 4096);
    }

    #[test]
    fn single_account_switch_script_parses() {
        let cfg = cfg_with(&[("a", "free.nokaA")]);
        let out = std::process::Command::new("sh")
            .args(["-n", "-c", &super::switch_off_script(&cfg, "free.nokaA")])
            .output()
            .expect("run sh -n");
        assert!(out.status.success());
        let out = std::process::Command::new("sh")
            .args(["-n", "-c", &super::wait_pids_gone_script(&["free.nokaA".into()])])
            .output()
            .expect("run sh -n");
        assert!(out.status.success());
    }

    #[test]
    fn health_probe_script_is_valid() {
        let out = std::process::Command::new("sh")
            .args(["-n", "-c", super::HEALTH_SCRIPT])
            .output()
            .expect("run sh -n");
        assert!(out.status.success());
    }
}
