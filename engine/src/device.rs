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

fn hidden(mut cmd: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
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

static ROOT_REPORT: std::sync::OnceLock<RootReport> = std::sync::OnceLock::new();

/// Probe every candidate once and cache the outcome.
pub fn probe_root() -> &'static RootReport {
    ROOT_REPORT.get_or_init(run_probe)
}

/// Probe again, ignoring the cache — used by the "check again" button after the
/// user grants root. A successful result is kept for the rest of the session.
pub fn reprobe_root() -> RootReport {
    let fresh = run_probe();
    if fresh.ok() {
        let _ = ROOT_REPORT.set(fresh.clone());
    }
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
    match &probe_root().shell {
        Some(s) => s.as_str(),
        None => "sh",
    }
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

/// What a client is doing right now, judged from its own log file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClientState {
    /// No process.
    Dead,
    /// Running, but not in a game: at the Roblox home screen, kicked, or
    /// torn down (log shows setStage other than UGCGame, or a disconnect).
    Disconnected,
    /// In a game (log shows `! Joining game` or `setStage: (stage:UGCGame)`).
    InGame,
    /// In the middle of a teleport to another place/server (log shows
    /// doTeleport / Teleported markers and the old server's disconnect).
    Teleporting,
    /// Left the game because the app was sent to the background (Roblox
    /// `endGameInBackground`): not a drop, so the engine must not restart it.
    Backgrounded,
    /// Process alive but its log has no usable markers yet (fresh launch or
    /// log not written): never treated as offline.
    Starting,
}

/// A healthy Roblox join logs `! Joining game` before `setStage UGCGame`.
/// A failed join (HTTP 529 / expired session) reaches UGCGame with no join
/// line and the error dialog stops the log from advancing. Treat that as a
/// drop once the log has been quiet for 20s or has moved 15s past UGCGame.
fn stuck_join_error(
    join_line: u64,
    ugc_no_join: Option<f64>,
    log_age_s: i64,
    last_elapsed: Option<f64>,
) -> bool {
    if join_line > 0 {
        return false;
    }
    let Some(ugc) = ugc_no_join else {
        return false;
    };
    if log_age_s >= 20 {
        return true;
    }
    last_elapsed
        .map(|p| p - ugc >= 15.0)
        .unwrap_or(false)
}

/// Richer per-client probe: state plus the join marker that identifies the
/// current session (log file + line number) and the place it joined.
#[derive(Clone, Debug)]
pub struct ClientProbe {
    pub state: ClientState,
    pub join_line: u64,
    pub place_id: String,
    pub log_name: String,
}

impl Default for ClientProbe {
    fn default() -> Self {
        Self {
            state: ClientState::Dead,
            join_line: 0,
            place_id: "0".into(),
            log_name: "-".into(),
        }
    }
}

fn probe_script(pkgs: &[&str]) -> String {
    let mut script = String::from(
        // AppCloner clones keep a PersistentAppService process alive even
        // when the Roblox UI is gone, so pidof alone is not "running": the
        // client must also own a real activity record.
        "if [ ! -s /data/local/tmp/.monke_act ] || [ $(( $(date +%s) - $(stat -c %Y /data/local/tmp/.monke_act 2>/dev/null || echo 0) )) -gt 2 ]; then if mkdir /data/local/tmp/.monke_act.lock 2>/dev/null; then T=/data/local/tmp/.monke_act.$$; dumpsys activity activities > $T 2>/dev/null && mv $T /data/local/tmp/.monke_act; rmdir /data/local/tmp/.monke_act.lock 2>/dev/null; else sleep 1; fi; fi; for p in ",
    );
    script.push_str(&pkgs.join(" "));
    script.push_str(
        r#"; do pid=$(pidof $p | head -1); if [ -z "$pid" ]; then echo "STATE $p dead"; continue; fi; grep -q "$p/" /data/local/tmp/.monke_act 2>/dev/null || { echo "STATE $p dead"; continue; }; S=$(stat -c %Y /proc/$pid 2>/dev/null); L=""; for f in $(ls -t /data/data/$p/files/appData/logs/*_last.log 2>/dev/null); do M=$(stat -c %Y "$f" 2>/dev/null); if [ -n "$S" ] && [ -n "$M" ] && [ "$M" -lt "$((S - 5))" ]; then continue; fi; L="$f"; break; done; if [ -z "$L" ]; then echo "STATE $p nolog"; continue; fi; echo "STATE $p ok"; J=$(grep -anF "! Joining game" "$L" 2>/dev/null | tail -1); [ -n "$J" ] && echo "JOIN $p $J"; grep -anF -e "! Joining game" -e "setStage: (stage:" -e "Server RobloxGitHash" -e "doTeleport" -e "finishTeleportWithJoinScript" -e "SessionTransitionFSM] Teleported." -e "raiseTeleportInitFailedEvent" -e "Teleport failed" -e "Teleport init failed" -e "Detected application backgrounding" -e "nativeAppBridgeV2LeaveGame" -e "endGameInBackground" -e "Lost connection with reason" -e "Client:Disconnect" -e "Destroying MegaReplicator" -e "Time to disconnect replication data" -e "Teleporting to" -e "teleportPlaceId" -e "Lost connection" -e "Connection lost" -e "Disconnected from" -e "Kicked" "$L" 2>/dev/null | tail -30 | sed "s|^|EV $p |"; echo "LOG $p $(basename $L)"; echo "AGE $p $(( $(date +%s) - $(stat -c %Y "$L" 2>/dev/null || echo 0) ))"; echo "PROG $p $(tail -n 1 "$L" 2>/dev/null | cut -d, -f2)"; done"#,
    );
    script
}

/// One shell round trip for every package: pidof, log markers, place id.
pub fn client_probes(
    cfg: &Config,
    pad_code: &str,
    packages: &[String],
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

    let script = probe_script(&pkgs);
    let out = run_script(cfg, pad_code, &script)?;
    for pkg in &pkgs {
        map.insert(pkg.to_string(), ClientProbe::default());
    }
    // Events arrive in log order as "EV <pkg> <line>:<text>".
    let mut events: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut logs: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut ages: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let mut progs: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for line in out.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("STATE ") {
            let mut it = rest.splitn(2, ' ');
            let Some(pkg) = it.next() else { continue };
            let kind = it.next().unwrap_or("dead");
            if let Some(probe) = map.get_mut(pkg) {
                probe.state = match kind {
                    "dead" => ClientState::Dead,
                    "nolog" => ClientState::Starting,
                    // Process alive with a fresh log but no marker parsed yet.
                    _ => ClientState::Disconnected,
                };
            }
        } else if let Some(rest) = line.strip_prefix("JOIN ") {
            let mut it = rest.splitn(2, ' ');
            if let (Some(pkg), Some(body)) = (it.next(), it.next()) {
                if let Some(probe) = map.get_mut(pkg) {
                    let (num, content) = match body.split_once(':') {
                        Some((n, c)) => (n.parse::<u64>().unwrap_or(0), c),
                        None => (0, body),
                    };
                    if num > 0 {
                        probe.join_line = num;
                        if let Some(pos) = content.find(" place ") {
                            let digits: String = content[pos + " place ".len()..]
                                .chars()
                                .take_while(|c| c.is_ascii_digit())
                                .collect();
                            if !digits.is_empty() {
                                probe.place_id = digits;
                            }
                        }
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("LOG ") {
            let mut it = rest.splitn(2, ' ');
            if let (Some(pkg), Some(name)) = (it.next(), it.next()) {
                logs.insert(pkg.to_string(), name.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("AGE ") {
            let mut it = rest.splitn(2, ' ');
            if let (Some(pkg), Some(v)) = (it.next(), it.next()) {
                if let Ok(n) = v.trim().parse::<i64>() {
                    ages.insert(pkg.to_string(), n);
                }
            }
        } else if let Some(rest) = line.strip_prefix("PROG ") {
            let mut it = rest.splitn(2, ' ');
            if let (Some(pkg), Some(v)) = (it.next(), it.next()) {
                if let Ok(n) = v.trim().parse::<f64>() {
                    progs.insert(pkg.to_string(), n);
                }
            }
        } else if let Some(rest) = line.strip_prefix("EV ") {
            let mut it = rest.splitn(2, ' ');
            if let (Some(pkg), Some(body)) = (it.next(), it.next()) {
                events.entry(pkg.to_string()).or_default().push(body.to_string());
            }
        }
    }
    let all_pkgs: Vec<String> = map.keys().cloned().collect();
    for pkg in all_pkgs {
        let evs = events.get(&pkg).cloned().unwrap_or_default();
        let Some(probe) = map.get_mut(&pkg) else { continue };
        if let Some(name) = logs.get(&pkg) {
            probe.log_name = name.clone();
        }
        if probe.state == ClientState::Dead || probe.state == ClientState::Starting {
            continue;
        }
        if evs.is_empty() {
            // Fresh log with no matching markers yet: client is still booting.
            probe.state = ClientState::Starting;
            continue;
        }
        let mut last_join: Option<(u64, String)> = None;
        let mut state = probe.state;
        let mut teleporting = false;
        // Roblox leaves the game when another app comes to the foreground
        // (endGameInBackground). That is not a drop, so remember that the
        // backgrounding came first and do not count the leave as offline.
        let mut bg_leave = false;
        // Teleport transition state: set by doTeleport/Teleported, stays
        // Teleporting through the new `! Joining game` line until the new
        // server confirms (Server RobloxGitHash / setStage UGCGame). The old
        // server's teardown logs Client:Disconnect *after* the join line, so
        // cleanup markers within a few seconds of the join are ignored; a
        // cleanup marker later than that means the new connection failed.
        let mut join_pending_elapsed: Option<f64> = None;
        // Last join line + the moment the new server actually confirmed
        // (Server RobloxGitHash / setStage UGCGame after that join). nokaB logs
        // showed the old server's Client:Disconnect arriving even AFTER the
        // new server's RobloxGitHash on slow teleports, which flipped a
        // successful teleport to Disconnected. A cleanup marker within 10s of
        // the ready marker is stale teardown, not a drop.
        let mut join_elapsed: Option<f64> = None;
        let mut ready_elapsed: Option<f64> = None;
        // A join that failed (e.g. Roblox Join Error 529 / expired session)
        // reaches setStage UGCGame but never logs `! Joining game`; the
        // dialog then freezes the log. Remember the UGCGame moment so we can
        // stop calling this Starting forever.
        let mut ugc_no_join: Option<f64> = None;
        for body in &evs {
            let (num, content) = match body.split_once(':') {
                Some((n, c)) => (n.parse::<u64>().unwrap_or(0), c),
                None => (0, body.as_str()),
            };
            // Roblox log lines carry elapsed seconds as the 2nd CSV field
            // (timestamp,elapsed,thread,...). Used only for the 6s teardown
            // window - never for place ids.
            let elapsed_s: Option<f64> = content
                .split(',')
                .nth(1)
                .and_then(|v| v.trim().parse::<f64>().ok());
            if content.contains("Detected application backgrounding")
                || content.contains("nativeAppBridgeV2LeaveGame")
                || content.contains("endGameInBackground")
            {
                bg_leave = true;
            } else if content.contains("! Joining game") {
                last_join = Some((num, content.to_string()));
                bg_leave = false;
                join_elapsed = elapsed_s;
                ready_elapsed = None;
                if teleporting {
                    // Still inside the teleport handshake: wait for the new
                    // server's ready marker before calling it In game.
                    join_pending_elapsed = elapsed_s;
                    state = ClientState::Teleporting;
                } else {
                    state = ClientState::InGame;
                }
            } else if content.contains("doTeleport")
                || content.contains("finishTeleportWithJoinScript")
                || content.contains("Teleported.")
                || content.contains("Teleporting to")
                || content.contains("teleportPlaceId")
            {
                teleporting = true;
                join_pending_elapsed = None;
                join_elapsed = None;
                ready_elapsed = None;
                bg_leave = false;
                state = ClientState::Teleporting;
            } else if let Some(pos) = content.find("setStage: (stage:") {
                let tail = &content[pos + "setStage: (stage:".len()..];
                let stage = tail.split(')').next().unwrap_or("");
                if stage == "UGCGame" {
                    if last_join.is_none() && probe.join_line == 0 {
                        ugc_no_join = elapsed_s;
                    }
                    bg_leave = false;
                    if join_elapsed.is_some() {
                        ready_elapsed = elapsed_s;
                    }
                    if teleporting {
                        if join_pending_elapsed.is_some() {
                            teleporting = false;
                            join_pending_elapsed = None;
                            state = ClientState::InGame;
                        } else {
                            state = ClientState::Teleporting;
                        }
                    } else {
                        state = ClientState::InGame;
                    }
                } else if teleporting || join_pending_elapsed.is_some() {
                    // Loading screen of the teleport destination.
                    state = ClientState::Teleporting;
                } else if bg_leave {
                    state = ClientState::Backgrounded;
                } else if probe.join_line == 0 {
                    // setStage Native / InitializedLuaApp / LuaApp before the
                    // first `! Joining game` of a fresh log: booting, not a drop.
                    state = ClientState::Starting;
                } else {
                    state = ClientState::Disconnected;
                }
            } else if content.contains("Server RobloxGitHash") {
                // The place's server scripts started: the connection is real.
                teleporting = false;
                join_pending_elapsed = None;
                if join_elapsed.is_some() {
                    ready_elapsed = elapsed_s;
                }
                bg_leave = false;
                state = ClientState::InGame;
            } else if content.contains("raiseTeleportInitFailedEvent")
                || content.contains("Teleport failed")
                || content.contains("Teleport init failed")
            {
                // Teleport failure dialog / error: the client is stuck on the
                // error and is no longer in a playable game session.
                teleporting = false;
                join_pending_elapsed = None;
                state = if bg_leave {
                    ClientState::Backgrounded
                } else {
                    ClientState::Disconnected
                };
            } else if content.contains("Lost connection with reason")
                || content.contains("Lost connection")
                || content.contains("Connection lost")
                || content.contains("Disconnected from")
                || content.contains("Kicked")
            {
                // Explicit connection failure: real drop even mid-teleport.
                teleporting = false;
                join_pending_elapsed = None;
                state = if bg_leave {
                    ClientState::Backgrounded
                } else {
                    ClientState::Disconnected
                };
            } else if content.contains("Client:Disconnect")
                || content.contains("Destroying MegaReplicator")
                || content.contains("Time to disconnect replication data")
            {
                // Stale teardown right after the new server confirmed?
                let late_teardown = match (ready_elapsed, elapsed_s) {
                    (Some(re), Some(e)) => e - re <= 10.0,
                    _ => false,
                };
                if late_teardown && !teleporting {
                    // Keep InGame: old connection cleaning up after a slow
                    // teleport already completed successfully.
                } else if teleporting || join_pending_elapsed.is_some() {
                    // The old server's Client:Disconnect/Destroying MegaReplicator
                    // arrives several seconds after the new `! Joining game`
                    // line on slow teleports (observed 5.7-6.8s+). Stay
                    // Teleporting until the new server confirms with
                    // Server RobloxGitHash / setStage UGCGame; explicit
                    // connection-failure markers are handled above.
                    state = ClientState::Teleporting;
                } else if bg_leave {
                    state = ClientState::Backgrounded;
                } else {
                    state = ClientState::Disconnected;
                }
            } else if teleporting {
                state = ClientState::Teleporting;
            } else if bg_leave {
                state = ClientState::Backgrounded;
            } else {
                state = ClientState::Disconnected;
            }
        }
        // Background marker with no explicit leave marker yet: keep it in
        // the non-drop Backgrounded state instead of the initial default.
        if bg_leave && state == ClientState::Disconnected {
            state = ClientState::Backgrounded;
        }
        probe.state = state;
        // Roblox logs `setStage: UGCGame` a moment before the actual
        // `! Joining game` line. Until the join line exists there is no place
        // id yet - report Starting instead of In game place=0.
        if probe.state == ClientState::InGame && probe.join_line == 0 {
            probe.state = ClientState::Starting;
        }
        if probe.state == ClientState::Starting
            && stuck_join_error(
                probe.join_line,
                ugc_no_join,
                ages.get(&pkg).copied().unwrap_or(0),
                progs.get(&pkg).copied(),
            )
        {
            probe.state = ClientState::Disconnected;
        }
        if let Some((num, content)) = last_join {
            probe.join_line = num;
            if let Some(pos) = content.find(" place ") {
                let digits: String = content[pos + " place ".len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if !digits.is_empty() {
                    probe.place_id = digits;
                }
            }
        }
    }
    Ok(map)
}

/// Is the Monke app itself in the foreground? On these phones Roblox ends
/// its game when it goes to the background (`endGameInBackground`), so while
/// the user is reading this app the engine must not fight it by restarting.
/// True when the client's latest log file was written within `max_age_secs`,
/// i.e. the client is still progressing through a slow cold start.
pub fn client_log_active(
    cfg: &Config,
    pad_code: &str,
    package: &str,
    max_age_secs: u64,
) -> bool {
    let pkg = package.trim();
    if pkg.is_empty() {
        return false;
    }
    let script = format!(
        "f=$(ls -t /data/data/{pkg}/files/appData/logs/*_last.log 2>/dev/null | head -1); [ -n \"$f\" ] && [ $(( $(date +%s) - $(stat -c %Y \"$f\" 2>/dev/null || echo 0) )) -le {max_age_secs} ] && echo YES || echo NO"
    );
    run_script(cfg, pad_code, &script)
        .map(|o| o.contains("YES"))
        .unwrap_or(false)
}

pub fn monke_foreground(cfg: &Config, pad_code: &str) -> bool {
    let script = r#"dumpsys activity activities 2>/dev/null | grep -e mResumedActivity -e ResumedActivity: | head -1 | grep -q com.monke.tool && echo yes || echo no"#;
    run_script(cfg, pad_code, script)
        .map(|o| o.contains("yes"))
        .unwrap_or(false)
}

/// Current resumed activity component (e.g. free.nokaA/com.roblox...), or "".
/// Shell snippet: parse the resumed activity into `$FG` (`pkg/activity`, or "").
/// `dumpsys activity activities` first (`mResumedActivity` / `ResumedActivity:`);
/// falls back to `dumpsys window` `mCurrentFocus` when the resumed line is
/// missing/null (seen after focus changes on these phones).
const FG_DETECT: &str = r#"fg(){ R=$(dumpsys activity activities 2>/dev/null | grep -m1 -E 'mResumedActivity|ResumedActivity:' | sed 's/.*ActivityRecord{[^ ]* *[^ ]* *//;s/ .*//'); [ -n "$R" ] || R=$(dumpsys window 2>/dev/null | grep -m1 mCurrentFocus | sed 's/.*Window{[^ ]* *[^ ]* *//;s/}.*//'); case "$R" in */*) echo "$R";; *) echo "";; esac; }; FG=$(fg)"#;
const FG_REFRESH: &str = "FG=$(fg)";

/// Shell snippet: `$T` = task id of `pkg` from `am stack list` (empty if none).
fn task_of(pkg: &str) -> String {
    format!(r#"T=$(am stack list 2>/dev/null | grep -a "taskId=.*: {pkg}/" | head -1 | sed 's/.*taskId=\([0-9][0-9]*\).*/\1/')"#)
}

/// Fixed 2x2 quadrant slots for AppCloner floating windows (content rects).
/// Slot order: top-left, top-right, bottom-left, bottom-right.
pub fn window_slot_rects(cfg: &Config) -> [(i32, i32, i32, i32); 4] {
    let (w, h) = if cfg.screen_width > 0 && cfg.screen_height > 0 {
        (
            cfg.screen_width.max(cfg.screen_height) as i32,
            cfg.screen_width.min(cfg.screen_height) as i32,
        )
    } else {
        (1600, 900)
    };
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
pub fn layout_window_script(cfg: &Config, packages: &[String]) -> String {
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
    let rects = window_slot_rects(cfg);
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
    let script = layout_window_script(cfg, &pkgs);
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

/// Persistent root watchdog that keeps the configured resolution/density and
/// locked landscape rotation even after the Monke app is closed. Runs from
/// /data/local/tmp via nohup as root, so it survives the app process.
fn display_keeper_script(width: i32, height: i32, smallest_width_dp: i32) -> String {
    let (base_w, base_h) = if width <= height {
        (width, height)
    } else {
        (height, width)
    };
    let density = if smallest_width_dp > 0 {
        ((base_w as f64) * 160.0 / (smallest_width_dp as f64)).round() as i32
    } else {
        0
    };
    let mut body = format!(
        "#!/system/bin/sh\nW={base_w}; H={base_h}; D={density}\nwhile true; do\n  S=$(wm size 2>/dev/null | grep -a 'Override size' | tail -1)\n  [ \"$S\" = \"Override size: ${{W}}x${{H}}\" ] || wm size ${{W}}x${{H}} >/dev/null 2>&1\n"
    );
    if density > 0 {
        body.push_str("  DN=$(wm density 2>/dev/null | grep -a 'Override density' | tail -1)\n  [ \"$DN\" = \"Override density: $D\" ] || wm density $D >/dev/null 2>&1\n");
    }
    body.push_str(
        "  R=$(settings get system user_rotation 2>/dev/null | tr -d ' \\r\\n')\n  A=$(settings get system accelerometer_rotation 2>/dev/null | tr -d ' \\r\\n')\n  if [ \"$R\" != \"1\" ] || [ \"$A\" != \"0\" ]; then\n    settings put system accelerometer_rotation 0 >/dev/null 2>&1\n    settings put system user_rotation 1 >/dev/null 2>&1\n    wm set-user-rotation lock 1 >/dev/null 2>&1\n  fi\n  sleep 3\ndone\n",
    );
    body
}

pub fn start_display_keeper(width: i32, height: i32, smallest_width_dp: i32) -> Result<String, String> {
    if width <= 0 || height <= 0 {
        return Ok("disabled".into());
    }
    let body = display_keeper_script(width, height, smallest_width_dp);
    let script = format!(
        "P=$(cat /data/localdump_display_keep.pid 2>/dev/null); [ -n \"$P\" ] && kill $P 2>/dev/null; echo {} | base64 -d > /data/localdump_display_keep.sh; chmod 755 /data/localdump_display_keep.sh; nohup /system/bin/sh /data/localdump_display_keep.sh >/dev/null 2>&1 & echo $! > /data/localdump_display_keep.pid; echo keeper-ok",
        b64(&body)
    );
    run_on_this_device(&script)
}

pub fn stop_display_keeper() -> Result<String, String> {
    let script = "P=$(cat /data/localdump_display_keep.pid 2>/dev/null); [ -n \"$P\" ] && kill $P 2>/dev/null; rm -f /data/localdump_display_keep.pid /data/localdump_display_keep.sh; echo keeper-stopped";
    run_on_this_device(script)
}

pub fn display_keeper_running() -> bool {
    run_on_this_device("P=$(cat /data/localdump_display_keep.pid 2>/dev/null); [ -n \"$P\" ] && kill -0 $P 2>/dev/null && echo yes || echo no")
        .map(|o| o.contains("yes"))
        .unwrap_or(false)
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
        r#"{stop}; {wait}; rm -f /data/data/{pkg}/app_webview/Default/Cookies /data/data/{pkg}/app_webview/Default/Cookies-journal /data/data/{pkg}/files/appData/LocalStorage/appStorage.json; am force-stop {pkg} >/dev/null 2>&1; true"#
    )
}

/// Explicitly relaunch a logged-out client to its LauncherAliasMain activity
/// (Roblox's login/startup launcher) instead of the place deep link.
pub fn login_launch_script(package: &str) -> String {
    let pkg = package.trim();
    format!(
        "am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n {pkg}/com.roblox.client.startup.LauncherAliasMain >/dev/null 2>&1; true"
    )
}

pub fn logout_script(cfg: &Config, package: &str) -> String {
    format!(
        "{}; {}",
        logout_only_script(cfg, package),
        login_launch_script(package)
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

/// BootReceiver: explicitly open the Monke UI via am start MainActivity.
pub fn open_monke_script() -> String {
    "am start -n com.monke.tool/.MainActivity >/dev/null 2>&1; sleep 1; true".to_string()
}

/// Bring the Monke app to the foreground using task focus only (no activity
/// launch). No launcher task fallback.
pub fn monke_foreground_script() -> String {
    let mut s = String::from(FG_DETECT);
    s.push_str(r#"; case "$FG" in com.monke.tool/*) ;; *) "#);
    s.push_str(&task_of("com.monke.tool"));
    s.push_str(r#"; if [ -n "$T" ]; then am task focus "$T" >/dev/null 2>&1; sleep 3; fi; "#);
    s.push_str(FG_REFRESH);
    s.push_str(r#"; case "$FG" in com.monke.tool/*|com.android.mxLauncher3/*|*/.FallbackHome|*com.android.launcher3.Launcher*) ;; *) echo "BLOCKED_FOREGROUND monke"; exit 42 ;; esac ;; esac"#);
    s
}

/// Simple foreground guard: if the target package is resumed, task-focus the
/// next configured client task, wait 3 seconds, then let the caller kill it.
/// Falls back to task-focusing Monke's existing task if no other client task
/// exists. Never starts MainActivity; if the target is still resumed, print
/// BLOCKED_FOREGROUND and exit 42.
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
    s.push_str(&format!(r#"; case "$FG" in {pkg}/*) SWITCHED=0; "#));
    for c in &ordered {
        s.push_str(r#"if [ "$SWITCHED" = 0 ]; then "#);
        s.push_str(&task_of(c));
        s.push_str(r#"; if [ -n "$T" ]; then am task focus "$T" >/dev/null 2>&1; sleep 3; SWITCHED=1; fi; fi; "#);
    }
    s.push_str(r#"if [ "$SWITCHED" = 0 ]; then "#);
    s.push_str(&task_of("com.monke.tool"));
    s.push_str(r#"; if [ -n "$T" ]; then am task focus "$T" >/dev/null 2>&1; sleep 3; fi; fi; "#);
    s.push_str(FG_REFRESH);
    s.push_str(&format!(r#"; case "$FG" in {pkg}/*) echo "BLOCKED_FOREGROUND {pkg}"; exit 42 ;; esac ;; esac"#));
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
        r#"sleep 1; i=0; while [ $i -lt 8 ]; do T=$(am stack list 2>/dev/null | grep -a "taskId=.*: {pkg}/" | head -1); [ -z "$T" ] && break; sleep 1; i=$((i+1)); done; sleep 1"#
    )
}

/// Join command:
/// `am start [-S] -a android.intent.action.VIEW -n <pkg>/<activity> -d roblox://placeID=<server>`.
/// `force_stop=true` adds `-S` after the foreground guard (restart/rejoin);
/// initial launch uses force_stop=false and an explicit MAIN start first.
pub fn join_command(cfg: &Config, package: &str, server: &str, force_stop: bool) -> String {
    let pkg = package.trim();
    let target = format!("{pkg}/{}", crate::model::ROBLOX_ACTIVITY);
    let data = if server.chars().all(|c| c.is_ascii_digit()) && !server.is_empty() {
        format!("roblox://placeID={server}")
    } else {
        format!("\"{server}\"")
    };
    // After the deep link, focus the new task: when another app (Monke
    // MainActivity) is resumed, `am start` creates the client task in the
    // background (visible=false) and it never draws until brought forward.
    let focus = format!(
        r#"; sleep 1; i=0; while [ $i -lt 6 ]; do {task}; [ -n "$T" ] && break; sleep 1; i=$((i+1)); done; [ -n "$T" ] && am task focus "$T" >/dev/null 2>&1"#,
        task = task_of(pkg)
    );
    if force_stop {
        // Restart: switch away + force-stop the target so its task/services are
        // gone, wait for task cleanup, then open the deep link (no `-S`).
        let stop = kill_script(cfg, pkg);
        let wait = wait_dead_task_script(pkg);
        format!("{stop}; {wait}; am start -a android.intent.action.VIEW -n {target} -d {data}{focus}")
    } else {
        // Cold launch joins directly with the deep link (no MAIN activity step).
        format!("am start -a android.intent.action.VIEW -n {target} -d {data}{focus}")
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
    use super::stuck_join_error;

    #[test]
    fn probe_script_queries_teleport_failure_markers() {
        let s = super::probe_script(&["free.nokaC"]);
        assert!(s.contains("raiseTeleportInitFailedEvent"));
        assert!(s.contains("Teleport failed"));
    }

    #[test]
    fn join_error_detected_when_ugc_stage_has_no_join_line() {
        // Roblox error 529: UGCGame reached at 22s, log frozen, no Joining game.
        assert!(stuck_join_error(0, Some(22.0), 64, Some(23.6)));
        // Log still active and has moved >15s past UGCGame without a join line.
        assert!(stuck_join_error(0, Some(22.0), 0, Some(40.0)));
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
        let cfg = cfg_with(&[("a", "free.nokaA"), ("b", "free.nokaB")]);
        let r = super::window_slot_rects(&cfg);
        assert_eq!(r[0], (0, 80, 800, 470));
        assert_eq!(r[1], (800, 80, 1600, 470));
        assert_eq!(r[2], (0, 510, 800, 900));
        assert_eq!(r[3], (800, 510, 1600, 900));
        let script = super::layout_window_script(&cfg, &["free.nokaB".into(), "free.nokaA".into()]);
        assert!(script.contains("app_cloner_current_window_left\" value=\"0\""));
        assert!(script.contains("app_cloner_current_window_left\" value=\"800\""));
        assert!(script.contains("chown $U:$G"));
        assert!(script.contains("free.nokaA_preferences.xml"));
    }

    #[test]
    fn foreground_scripts_use_task_focus_and_verify_resumed() {
        let cfg = cfg_with(&[("a", "free.nokaA"), ("b", "free.nokaB")]);
        let scripts = [
            super::kill_script(&cfg, "free.nokaA"),
            super::switch_off_script(&cfg, "free.nokaA"),
            super::monke_foreground_script(),
        ];
        for s in &scripts {
            assert!(!s.contains("task lock"), "task lock must be gone: {s}");
            assert!(!s.contains(".MainActivity"), "no MainActivity launch for foregrounding: {s}");
            assert!(!s.contains("no_show_until"), "no showClients suppression marker: {s}");
            assert!(!s.contains("exit 0"), "embedded snippet must not exit 0: {s}");
            assert_eq!(
                s.matches("case ").count(),
                s.matches("esac").count(),
                "unbalanced case/esac: {s}"
            );
            assert!(s.len() < 4096, "script too long for async-cmd: {}", s.len());
        }
        let sw = super::switch_off_script(&cfg, "free.nokaA");
        assert!(sw.contains("am task focus"));
        assert!(sw.contains("free.nokaB/"));
        assert!(sw.contains("sleep 3"));
        assert!(!sw.contains(".MainActivity"));
        assert!(!sw.contains("no_show_until"));
        assert!(!sw.contains("FallbackHome"));
        assert!(!sw.contains("mxLauncher3"));
        assert!(sw.contains("BLOCKED_FOREGROUND free.nokaA"));
        assert!(sw.contains("exit 42"));
        let kill = super::kill_script(&cfg, "free.nokaA");
        assert!(kill.contains("am force-stop free.nokaA"));
        let join = super::join_command(&cfg, "free.nokaA", "123", false);
        assert!(join.contains("am task focus"));
        let mfg = super::monke_foreground_script();
        assert!(mfg.contains("am task focus"));
        assert!(!mfg.contains(".MainActivity"));
        // Worst case: 4 configured client packages still under async-cmd's limit.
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
            ("logout", super::logout_script(&cfg, "free.nokaB")),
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
    fn healthy_join_and_normal_boot_are_not_join_errors() {
        // Healthy join has a Joining game line before UGCGame.
        assert!(!stuck_join_error(219, Some(4.7), 0, Some(5.0)));
        // Still booting: no UGCGame marker yet.
        assert!(!stuck_join_error(0, None, 30, Some(30.0)));
        // UGCGame just reached and log is fresh: give it time.
        assert!(!stuck_join_error(0, Some(22.0), 2, Some(23.0)));
    }
}

