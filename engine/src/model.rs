//! Domain types and persistence for Monke Tool.
//!
//! Mirrors the behaviour of the original Python tool: accounts are Roblox
//! users monitored through the presence API; when one drops offline the app
//! force-restarts the matching client package into a configured place.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Instant;

/// Roblox deep-link activity. `VIEW` + this component is required or Roblox
/// ignores the `roblox://` URI entirely.
pub const ROBLOX_ACTIVITY: &str = "com.roblox.client.ActivityProtocolLaunch";

pub const DEFAULT_CHECK_INTERVAL: u64 = 60;
pub const DEFAULT_DOUBLE_CHECK_INTERVAL: u64 = 15;
pub const DEFAULT_DOUBLE_CHECK_COUNT: u32 = 1;
pub const DEFAULT_LAUNCH_TIMEOUT: u64 = 180;
pub const DEFAULT_MAX_FAILURES: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Status {
    #[default]
    Idle,
    Online,
    Offline,
    Launching,
    Restarting,
    Timeout,
    Failed,
    Error,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Idle => "Idle",
            Status::Online => "Online",
            Status::Offline => "Offline",
            Status::Launching => "Launching",
            Status::Restarting => "Restarting",
            Status::Timeout => "Timeout",
            Status::Failed => "Failed",
            Status::Error => "Error",
        }
    }

    pub fn is_online(self) -> bool {
        matches!(self, Status::Online)
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Status::Launching | Status::Restarting)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum DeviceMode {
    /// Control a VSPhone cloud phone through the VS CLI (`vs.exe`).
    VsCloud,
    /// Talk to a locally connected device over `adb`.
    LocalAdb,
    /// Run commands on this device through a root shell (`su`/`vu`), the
    /// same model as the original Termux tool.
    LocalShell,
}

impl Default for DeviceMode {
    fn default() -> Self {
        // On Android there is no vs.exe or adb; the app *is* on the device.
        #[cfg(target_os = "android")]
        {
            DeviceMode::LocalShell
        }
        #[cfg(not(target_os = "android"))]
        {
            DeviceMode::VsCloud
        }
    }
}

impl DeviceMode {
    pub fn label(self) -> &'static str {
        match self {
            DeviceMode::VsCloud => "VSPhone cloud",
            DeviceMode::LocalAdb => "Local ADB",
            DeviceMode::LocalShell => "This device (root)",
        }
    }

    /// Modes that can scan the device for signed-in Roblox accounts.
    pub fn can_scan(self) -> bool {
        matches!(self, DeviceMode::VsCloud | DeviceMode::LocalShell)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct Account {
    pub username: String,
    pub user_id: String,
    /// Android package, e.g. `free.nokaA` or `com.roblox.client`.
    pub package: String,
    /// Optional per-account place override (empty = use `default_server`).
    pub server: String,
    /// Optional per-account device override (empty = use `pad_code`).
    pub pad_code: String,
}

impl Account {
    pub fn package_or_default(&self) -> &str {
        if self.package.trim().is_empty() {
            "com.roblox.client"
        } else {
            self.package.trim()
        }
    }
}

fn d_launch_timeout() -> u64 {
    DEFAULT_LAUNCH_TIMEOUT
}
fn d_max_failures() -> u32 {
    DEFAULT_MAX_FAILURES
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Config {
    pub accounts: Vec<Account>,
    pub default_server: String,
    pub launch_timeout: u64,
    pub max_failures: u32,
    pub webhook_url: String,
    pub device_mode: DeviceMode,
    /// Path to `vs.exe`. Empty = auto-detect from LOCALAPPDATA.
    pub vs_exe: String,
    /// Primary VSPhone device (padCode) used by all accounts without an override.
    pub pad_code: String,
    /// ADB serial used in `LocalAdb` mode.
    pub adb_serial: String,
    /// Kill every Roblox client before the initial launch.
    pub kill_all_before_launch: bool,
    /// Seconds the engine waits for a launched client's pid to appear.
    pub launch_wait_s: u32,
    /// Pause between staggered client launches, in seconds.
    pub launch_gap_s: u32,
    /// How long a teleport may stay in flight before it is treated as a
    /// failed teleport and the client is rejoined.
    pub teleport_grace_s: u64,
    /// How long a fresh session is given to prove the executor ran its
    /// autoexec (heartbeat file).
    pub exec_wait_s: u64,
    /// Enable the executor heartbeat check on every new session.
    pub exec_check: bool,
    /// How often client state is polled, in seconds.
    pub poll_secs: u64,
    /// Kill every Roblox client after this many minutes of monitoring, then
    /// relaunch them (0 disables). Keeps long sessions fresh.
    pub kill_all_after_min: u64,
    /// Delay before the next client is launched once the previous one is
    /// actually in a game (initial launch sequence).
    pub launch_in_game_delay_s: u64,
    /// Display override applied with `wm size` / `wm density` (0 = leave alone).
    pub screen_width: u32,
    pub screen_height: u32,
    pub screen_dpi: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            default_server: "8304191830".to_string(),
            launch_timeout: d_launch_timeout(),
            max_failures: d_max_failures(),
            webhook_url: String::new(),
            device_mode: DeviceMode::default(),
            vs_exe: String::new(),
            pad_code: String::new(),
            adb_serial: String::new(),
            kill_all_before_launch: true,
            launch_wait_s: 30,
            launch_gap_s: 6,
            teleport_grace_s: 180,
            exec_wait_s: 180,
            exec_check: true,
            poll_secs: 3,
            kill_all_after_min: 180,
            launch_in_game_delay_s: 10,
            // Auto display setup on app open: 900x1600 base, rotated to
            // landscape, smallest width 540dp.
            screen_width: 900,
            screen_height: 1600,
            screen_dpi: 540,
        }
    }
}

impl Config {
    pub fn config_path() -> PathBuf {
        Self::config_dir().join("monke-config.json")
    }

    /// Resolved per-account display state written by the engine for the web
    /// dashboard (single source of truth so both UIs show the same labels).
    pub fn runtime_state_path() -> PathBuf {
        Self::config_dir().join("runtime-state.tsv")
    }

    fn config_dir() -> PathBuf {
        #[cfg(target_os = "android")]
        {
            // The APK's files dir is read-only-adjacent (inside the APK) and
            // current_exe points there, so use app-private storage instead.
            // Package name must match `[package.metadata.android] package`.
            return PathBuf::from("/data/data/com.monke.tool/files");
        }
        #[cfg(not(target_os = "android"))]
        {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| PathBuf::from("."))
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(cfg) => cfg,
                Err(_) => {
                    // Keep the broken file instead of letting the next save
                    // silently replace it with defaults.
                    let backup = path.with_file_name("monke-config.invalid.json");
                    let _ = std::fs::write(&backup, &text);
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Atomic replace: a process kill mid-save must never leave a truncated
        // config (which would load as zero accounts until the next scan).
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        match std::fs::rename(&tmp, &path) {
            Ok(()) => Ok(()),
            Err(_) => {
                let _ = std::fs::remove_file(&tmp);
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
            }
        }
    }

    /// Resolve `vs.exe`, falling back to the per-user install location.
    pub fn vs_exe_path(&self) -> PathBuf {
        if !self.vs_exe.trim().is_empty() {
            return PathBuf::from(self.vs_exe.trim());
        }
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        PathBuf::from(local).join("VS").join("bin").join("vs.exe")
    }

    pub fn effective_server(&self, account: &Account) -> String {
        if account.server.trim().is_empty() {
            self.default_server.trim().to_string()
        } else {
            account.server.trim().to_string()
        }
    }

    pub fn effective_pad(&self, account: &Account) -> String {
        if account.pad_code.trim().is_empty() {
            self.pad_code.trim().to_string()
        } else {
            account.pad_code.trim().to_string()
        }
    }
}

#[derive(Clone, Debug)]
pub struct AccountRuntime {
    pub account: Account,
    pub status: Status,
    pub failures: u32,
    pub restarts: u32,
    pub online_since: Option<Instant>,
    /// When the client was first seen teleporting. Used to give a teleport
    /// the teleport grace to land before treating it as failed.
    pub disconnect_since: Option<Instant>,
    /// When the engine last launched/rejoined this client. A freshly launched
    /// client has no join line yet, so it must not count as offline until the
    /// launch timeout runs out.
    pub launching_since: Option<Instant>,
    /// Extra launch grace granted while the client's own log is still making
    /// progress (slow cold start / heavily loaded cloud phone).
    pub launch_extra_s: u64,
    /// When the client first went to Backgrounded, used to recover when the
    /// phone is sitting on the launcher/another app instead of a Roblox client.
    pub backgrounded_since: Option<Instant>,
    /// When the client was first seen in Starting (booting) outside a launch.
    pub starting_since: Option<Instant>,
    /// A restart worker owns this account's visible state until it finishes.
    pub restarting: bool,
    pub last_check: Option<Instant>,
    /// Executor heartbeat for the current session: None = not checked yet,
    /// Some(true) = heartbeat seen, Some(false) = missing (client restarted).
    pub exec: Option<bool>,
    /// Live grace timer label shown next to the status pill (e.g. "teleport 95s",
    /// "exec 42s", "launch 30s"). Empty when no timer is running.
    pub timer: String,
    pub detail: String,
}

impl AccountRuntime {
    pub fn new(account: Account) -> Self {
        Self {
            account,
            status: Status::Idle,
            failures: 0,
            restarts: 0,
            online_since: None,
            disconnect_since: None,
            launching_since: None,
            launch_extra_s: 0,
            backgrounded_since: None,
            starting_since: None,
            restarting: false,
            last_check: None,
            exec: None,
            timer: String::new(),
            detail: String::new(),
        }
    }

    pub fn uptime(&self) -> Option<String> {
        self.online_since.map(|t| fmt_duration(t.elapsed().as_secs()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
    Action,
}

impl Level {
    pub fn tag(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Ok => " OK ",
            Level::Warn => "WARN",
            Level::Error => "ERR ",
            Level::Action => "ACT ",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub at: String,
    pub level: Level,
    pub msg: String,
}

pub fn fmt_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}
