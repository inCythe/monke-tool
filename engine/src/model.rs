//! Domain types and persistence for Monke Tool.
//!
//! Accounts are Roblox clients (one package each) whose state comes from the
//! client's logcat output; when one drops, the engine relaunches that package
//! into its configured place.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Instant;

/// Roblox deep-link activity. `VIEW` + this component is required or Roblox
/// ignores the `roblox://` URI entirely.
pub const ROBLOX_ACTIVITY: &str = "com.roblox.client.ActivityProtocolLaunch";

fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name.eq_ignore_ascii_case(key) {
            return Some(value.to_string());
        }
    }
    None
}

fn route_param(url: &str, prefix: &str) -> Option<String> {
    let path = url.split('?').next().unwrap_or(url);
    let pos = path.find(prefix)?;
    let digits: String = path[pos + prefix.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

/// Turn a configured server into a Roblox deep link.
///
/// Accepts a bare place id, a `roblox://` link, a private-server URL
/// (`games/<id>?privateServerLinkCode=<code>`) or a share link
/// (`/share?code=<code>&type=Server`). Returns "" when nothing usable.
pub fn parse_target(server: &str) -> String {
    let server = server.trim();
    if server.is_empty() {
        return String::new();
    }
    if server.chars().all(|c| c.is_ascii_digit()) {
        return format!("roblox://placeID={server}");
    }
    if server.starts_with("roblox://") {
        return server.to_string();
    }
    let code = query_param(server, "code");
    let kind = query_param(server, "type").unwrap_or_default();
    if server.contains("/share") && code.is_some() && kind.eq_ignore_ascii_case("server") {
        return format!(
            "roblox://navigation/share_links?code={}&type=Server",
            code.unwrap_or_default()
        );
    }
    let place = route_param(server, "/games/")
        .or_else(|| query_param(server, "placeId"))
        .or_else(|| query_param(server, "placeid"));
    let Some(place) = place else {
        return String::new();
    };
    let link_code = query_param(server, "privateServerLinkCode")
        .or_else(|| query_param(server, "linkCode"));
    match link_code {
        Some(c) => format!("roblox://placeId={place}&linkCode={c}"),
        None => format!("roblox://placeId={place}"),
    }
}

/// Serializes load-modify-save of `monke-config.json` (see `Config::update`).
static CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

/// 1: ban check and memory limit off (2026-12-27).
const DEFAULTS_REV: u32 = 2;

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
    /// Discord webhook: live status message refresh interval in seconds
    /// (0 = only event messages).
    pub webhook_interval_s: u64,
    /// Discord user id to mention on a ban / repeated join failure.
    pub webhook_ping: String,
    /// Attach a device screenshot to webhook messages.
    pub webhook_screenshot: bool,
    /// Include the colored account table in webhook embeds.
    pub webhook_accounts: bool,
    /// Include cookie lines in the accounts text file.
    pub webhook_cookies: bool,
    /// Send the accounts text file (`accounts.txt`) at every start of monitoring and
    /// when an account is on the list that was not sent before.
    pub webhook_accounts_file: bool,
    /// Also send it with every status message, always as the same message.
    pub webhook_accounts_every: bool,
    /// Word in every message with that file, to find it with Discord's search.
    pub webhook_accounts_tag: String,
    /// Send a message when monitoring starts / stops.
    pub webhook_started: bool,
    pub webhook_stopped: bool,
    /// Include the phone stats block (CPU/RAM/Swap/Disk/Temp/Uptime).
    pub webhook_device: bool,
    /// Send a full status webhook when an account drops / rejoins / is banned.
    pub webhook_events: bool,
    /// Restart a client when free memory stays under this percent; 0 = off.
    pub low_mem_pct: u32,
    /// Stop restarting an account that logs an experience ban.
    pub check_ban: bool,
    /// Ask Roblox now and then whether an account is locked or signed out, and
    /// stop restarting it then.
    pub check_locked: bool,
    /// Height in pixels of each client's screen inside Monke (always 16:9).
    /// Smaller is lighter for the phone.
    pub client_height: u32,
    /// Which changed defaults this file already has, see [`Config::parse`].
    /// Missing means none.
    #[serde(default)]
    pub defaults_rev: u32,
    /// Delay before the next client is launched once the previous one is
    /// actually in a game (initial launch sequence).
    pub launch_in_game_delay_s: u64,
    /// Milliseconds between card picture updates; 0 stops them.
    pub card_refresh_ms: u64,
    /// New card pictures as soon as there are any, instead of `card_refresh_ms`.
    pub card_live: bool,
    /// FPS cap of every client; 0 leaves it alone.
    pub client_fps_cap: u32,
    /// Lite mode: Roblox draws as little as it can, see [`Config::fps_cap`],
    /// [`Config::screen_px`], `device::LITE_FLAGS` and the script in the game.
    pub lite: bool,
    /// The game's 3D world is not drawn at all, only its buttons and menus.
    pub hide_3d: bool,
    /// Start monitoring by itself when the app is opened.
    pub start_on_open: bool,
    /// Width the card pictures are scaled to (240 / 360 / 480).
    pub card_picture_px: u32,
    pub show_card_pictures: bool,
    pub show_countdown_bar: bool,
    pub dim_closed_cards: bool,
    /// Accent colour of the app, a name from `Theme.kt`.
    pub accent: String,
    /// What is behind the pages, a name from `Scene.kt`.
    pub background: String,
    /// Everything else about the look; only `Theme.kt` knows what is in it.
    pub look: serde_json::Map<String, serde_json::Value>,
    /// Order accounts are launched in: `listed`, `abc` or `reverse`.
    pub launch_order: String,
    /// Seconds to wait before the first launch of a fresh start.
    pub start_delay_s: u64,
    /// Seconds between a failed join and the next try of the same account.
    pub rejoin_cooldown_s: u64,
    /// Hold a partial wake lock while monitoring.
    pub wake_lock: bool,
    /// Send a webhook message when an account rejoins.
    pub webhook_rejoin: bool,
    /// Send a webhook message when an account is banned.
    pub webhook_ban: bool,
    /// Force landscape through the app's transparent orientation overlay.
    pub landscape: bool,
    /// Logical landscape resolution applied with `wm size` / `wm density`
    /// (0 = leave alone). The base override is min x max, rotated by the
    /// orientation overlay into width x height landscape.
    pub screen_width: u32,
    pub screen_height: u32,
    pub screen_dpi: u32,
}

/// What Lite mode uses where nothing lower is set. `Theme.kt`'s page says so too.
pub const LITE_FPS: u32 = 30;
pub const LITE_HEIGHT: u32 = 360;

/// Accent and background of a new Monke.
const NEW_LOOK: (&str, &str) = ("mango", "logo");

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
            teleport_grace_s: 180,
            exec_wait_s: 180,
            exec_check: true,
            poll_secs: 3,
            kill_all_after_min: 180,
            webhook_interval_s: 300,
            webhook_ping: String::new(),
            webhook_screenshot: true,
            webhook_accounts: true,
            webhook_cookies: true,
            webhook_accounts_file: true,
            webhook_accounts_every: false,
            webhook_accounts_tag: "monke-accounts".into(),
            webhook_started: true,
            webhook_stopped: true,
            webhook_device: true,
            webhook_events: true,
            low_mem_pct: 0,
            check_ban: false,
            check_locked: true,
            client_height: 720,
            defaults_rev: DEFAULTS_REV,
            launch_in_game_delay_s: 10,
            card_refresh_ms: 1000,
            card_live: false,
            client_fps_cap: 0,
            lite: false,
            hide_3d: false,
            start_on_open: false,
            card_picture_px: 360,
            show_card_pictures: true,
            show_countdown_bar: true,
            dim_closed_cards: true,
            accent: NEW_LOOK.0.to_string(),
            background: NEW_LOOK.1.to_string(),
            look: Default::default(),
            launch_order: "listed".to_string(),
            start_delay_s: 0,
            rejoin_cooldown_s: 15,
            wake_lock: true,
            webhook_rejoin: true,
            webhook_ban: true,
            landscape: true,
            // 1600x900 landscape at 540dp smallest width -> base 900x1600,
            // density 900 * 160 / 540 = 267.
            screen_width: 1600,
            screen_height: 900,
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

    /// Persistent archive of every account ever seen (username, user id,
    /// package, cookie, last seen). Entries stay after logout/removal.
    pub fn archive_path() -> PathBuf {
        Self::config_dir().join("accounts-archive.json")
    }

    /// Temp file the root shell writes one package's cookie into (app files dir).
    pub fn cookie_cache_path(pkg: &str) -> PathBuf {
        Self::config_dir().join(format!("cookie_{pkg}.tmp"))
    }

    /// Where the latest screenshot PNG is written before webhook upload.
    pub fn screenshot_path() -> PathBuf {
        Self::config_dir().join("monke_shot.png")
    }

    /// The app's private folder.
    pub fn data_dir() -> PathBuf {
        Self::config_dir()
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

    /// Read a saved config. One from before a default changed gets the new
    /// value once; what is chosen after that stays.
    fn parse(text: &str) -> serde_json::Result<Self> {
        let mut cfg: Self = serde_json::from_str(text)?;
        if cfg.defaults_rev < 1 {
            cfg.check_ban = false;
            cfg.low_mem_pct = 0;
        }
        // The look of 0.14 for whoever never chose colours of their own.
        let own = |key: &str, usual: serde_json::Value| cfg.look.get(key).is_some_and(|v| *v != usual);
        if cfg.defaults_rev < 2
            && (cfg.accent == "violet" && cfg.background == "leaves")
            && !(own("ground", "night".into()) || own("round", 100.into()) || own("panel", 95.into()))
        {
            (cfg.accent, cfg.background) = (NEW_LOOK.0.into(), NEW_LOOK.1.into());
            for key in ["ground", "round", "panel"] {
                cfg.look.remove(key);
            }
        }
        cfg.defaults_rev = DEFAULTS_REV;
        Ok(cfg)
    }

    /// Save what [`Config::parse`] changed, so the dashboard, which reads the
    /// file itself, shows it too. Once per app start.
    pub fn save_new_defaults() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let old = std::fs::read_to_string(Self::config_path())
                .ok()
                .and_then(|t| serde_json::from_str::<Self>(&t).ok())
                .is_some_and(|c| c.defaults_rev < DEFAULTS_REV);
            if old {
                let _ = Self::update(|_| ());
            }
        });
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match Self::parse(&text) {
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

    /// Load, change and save the config as one step. Every writer on the
    /// phone (account sync, Settings, account buttons) goes through here so
    /// two of them cannot interleave and drop each other's changes.
    /// Keep shell calls out of `f`: it runs while the lock is held.
    pub fn update<R>(f: impl FnOnce(&mut Config) -> R) -> Result<(Config, R), String> {
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = Self::load();
        let out = f(&mut cfg);
        cfg.save()?;
        Ok((cfg, out))
    }

    /// Accounts in the order of their clients, which is also the launch order.
    pub fn sort_accounts(&mut self) {
        self.accounts.sort_by(|a, b| a.package_or_default().cmp(b.package_or_default()));
        match self.launch_order.as_str() {
            "abc" => self.accounts.sort_by(|a, b| a.username.cmp(&b.username)),
            "reverse" => self.accounts.reverse(),
            _ => {}
        }
    }

    /// Overlay every key of a settings JSON object onto this config, except
    /// `accounts`: the account list belongs to account sync and the account
    /// buttons, so a Settings save can never undo a scan or a logout that
    /// happened while the screen was open. Unknown keys are ignored.
    pub fn merge_settings(
        &mut self,
        incoming: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        let mut base = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        if let Some(obj) = base.as_object_mut() {
            for (k, v) in incoming {
                if k != "accounts" {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        *self = serde_json::from_value(base).map_err(|e| format!("invalid settings: {e}"))?;
        Ok(())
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

    /// The FPS cap that counts: the person's own, else Lite mode's, else 0.
    pub fn fps_cap(&self) -> u32 {
        if self.client_fps_cap == 0 && self.lite { LITE_FPS } else { self.client_fps_cap }
    }

    /// Height of each client's screen; Lite mode keeps it small.
    pub fn screen_px(&self) -> u32 {
        if self.lite { self.client_height.min(LITE_HEIGHT) } else { self.client_height }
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
    /// When that worker had closed the old client and started the new one. In
    /// game before that is still the old client.
    pub relaunched: Option<Instant>,
    /// When the monitor last began to read a log that says in game.
    pub in_game_at: Option<Instant>,
    pub last_check: Option<Instant>,
    /// Executor heartbeat for the current session: None = not checked yet,
    /// Some(true) = heartbeat seen, Some(false) = missing (client restarted).
    pub exec: Option<bool>,
    /// FPS of the game as its executor measured it, while that is fresh.
    pub fps: Option<u32>,
    /// Place id from the latest join marker ("0" = not joined yet).
    pub place_id: String,
    /// Experience-ban stop: set when the client logged a ban; cleared on a
    /// new account identity or manual restart.
    pub banned: bool,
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
            relaunched: None,
            in_game_at: None,
            last_check: None,
            exec: None,
            fps: None,
            place_id: String::new(),
            banned: false,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_sort_by_client() {
        let mut cfg = Config::default();
        for (user, pkg) in [("1", "free.nokaE"), ("2", "free.nokaA"), ("3", "free.nokaD")] {
            cfg.accounts.push(Account { username: user.into(), package: pkg.into(), ..Default::default() });
        }
        cfg.sort_accounts();
        assert_eq!(cfg.accounts.iter().map(|a| a.username.as_str()).collect::<Vec<_>>(), ["2", "3", "1"]);
    }

    #[test]
    fn merge_settings_keeps_accounts_and_applies_keys() {
        let mut cfg = Config::default();
        cfg.accounts.push(Account {
            username: "A".into(),
            package: "free.nokaA".into(),
            ..Default::default()
        });
        let incoming = serde_json::json!({
            "exec_wait_s": 99,
            "webhook_url": "https://example.invalid/hook",
            "accounts": [],
            "not_a_setting": true
        });
        cfg.merge_settings(incoming.as_object().unwrap()).unwrap();
        assert_eq!(cfg.exec_wait_s, 99);
        assert_eq!(cfg.webhook_url, "https://example.invalid/hook");
        assert_eq!(cfg.accounts.len(), 1, "settings must never replace accounts");
    }

    #[test]
    fn a_changed_default_reaches_an_old_config_once() {
        let old = r#"{"check_ban":true,"low_mem_pct":8,"launch_timeout":99,"keep_front":true,"panel":true,"auto_layout":false}"#;
        let mut cfg = Config::parse(old).unwrap();
        assert_eq!((cfg.check_ban, cfg.low_mem_pct, cfg.launch_timeout), (false, 0, 99));
        // Turned on again by hand: stays.
        cfg.merge_settings(serde_json::json!({"check_ban": true, "low_mem_pct": 5}).as_object().unwrap()).unwrap();
        let again = Config::parse(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!((again.check_ban, again.low_mem_pct), (true, 5));
    }

    #[test]
    fn lite_mode_lowers_only_what_is_higher() {
        let mut cfg = Config::default();
        assert_eq!((cfg.fps_cap(), cfg.screen_px()), (0, 720));
        cfg.lite = true;
        assert_eq!((cfg.fps_cap(), cfg.screen_px()), (30, 360));
        (cfg.client_fps_cap, cfg.client_height) = (10, 240);
        assert_eq!((cfg.fps_cap(), cfg.screen_px()), (10, 240));
        cfg.client_fps_cap = 60;
        assert_eq!(cfg.fps_cap(), 60, "the person's own cap wins");
    }

    #[test]
    fn the_new_look_replaces_only_the_old_usual_one() {
        let look = |json: &str| {
            let c = Config::parse(json).unwrap();
            (c.accent.clone(), c.background.clone(), c.look.get("ground").is_some(), c.look.get("size").is_some())
        };
        let new = |size| ("mango".to_string(), "logo".to_string(), false, size);
        assert_eq!(look(r#"{"accent":"violet","background":"leaves","defaults_rev":1}"#), new(false));
        // What is not about colours stays.
        assert_eq!(look(r#"{"accent":"violet","background":"leaves","look":{"ground":"night","round":100,"panel":95,"size":110},"defaults_rev":1}"#), new(true));
        // Chosen by the person, or chosen again since then.
        assert_eq!(look(r#"{"accent":"blue","background":"leaves","defaults_rev":1}"#).0, "blue");
        assert_eq!(look(r#"{"accent":"violet","background":"leaves","look":{"ground":"ocean"},"defaults_rev":1}"#).0, "violet");
        assert_eq!(look(r#"{"accent":"violet","background":"leaves","look":{"ground":"night"},"defaults_rev":2}"#).0, "violet");
    }

    #[test]
    fn the_look_is_kept_as_it_is_and_old_files_have_none() {
        let mut cfg = Config::parse(r#"{"accent":"blue"}"#).unwrap();
        assert!(cfg.look.is_empty() && !cfg.lite && !cfg.hide_3d);
        cfg.merge_settings(serde_json::json!({"look": {"theme": "ocean", "round": 160}}).as_object().unwrap()).unwrap();
        let again = Config::parse(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!((again.look["theme"].as_str(), again.look["round"].as_i64()), (Some("ocean"), Some(160)));
        // A new look replaces the old one, so what is back to normal is gone.
        cfg.merge_settings(serde_json::json!({"look": {}}).as_object().unwrap()).unwrap();
        assert!(cfg.look.is_empty());
    }

    #[test]
    fn merge_settings_rejects_wrong_types() {
        let mut cfg = Config::default();
        let incoming = serde_json::json!({ "exec_wait_s": "soon" });
        assert!(cfg.merge_settings(incoming.as_object().unwrap()).is_err());
        assert_eq!(cfg.exec_wait_s, 180, "failed merge leaves the config alone");
    }
}
