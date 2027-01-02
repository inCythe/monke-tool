//! Monitoring engine: the worker thread that folds each client's Roblox
//! logcat output into a state, relaunches dropped clients and keeps the
//! dashboard's data fresh.
//!
//! Design rules learned the hard way:
//! - Never join the worker from the UI thread (it can be inside a 150 s cloud
//!   round trip, which froze the window). `Engine::stop_async` hands the join to
//!   a throwaway thread.
//! - Launches are serial per device (one client at a time) but never block the
//!   monitor loop.
//! - Every sleep and probe must honour the stop flag.

use crate::apis;
use crate::device::{launch_sequence, truncate};
use crate::model::{fmt_duration, Account, Config, Level, Status};
use crate::state::{self, lock, log, set_status, SharedRef};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

// --- rejoin guard -----------------------------------------------------------
const TELEMETRY_EVERY: Duration = Duration::from_secs(30);
/// A running executor rewrites its heartbeat every 0.5s. If it goes silent
/// longer than this while the client is in game, mark it Not Loaded.
const EXEC_STALE_SECS: i64 = 12;
/// The heartbeat comes every 0.5 s and is read once per round.
const UP_FRESH_SECS: i64 = 5;

/// Set while manual Logout / Logout all is stopping clients and launching the
/// login page. Engine actions and spawned restart threads must stay out of the
/// way so a stale deep link cannot overwrite the login page.
pub static LOGOUT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

/// `(log outs running now, log outs begun so far)`.
static LOGOUTS: std::sync::Mutex<(usize, u64)> = std::sync::Mutex::new((0, 0));

/// Held for the length of a log out. Two may overlap: the flag stays set until
/// the last one is done.
pub struct LogoutPause;
impl LogoutPause {
    pub fn begin() -> Self {
        let mut l = LOGOUTS.lock().unwrap_or_else(|e| e.into_inner());
        l.0 += 1;
        l.1 += 1;
        LOGOUT_IN_PROGRESS.store(true, Ordering::SeqCst);
        Self
    }
}
impl Drop for LogoutPause {
    fn drop(&mut self) {
        let mut l = LOGOUTS.lock().unwrap_or_else(|e| e.into_inner());
        l.0 -= 1;
        if l.0 == 0 {
            LOGOUT_IN_PROGRESS.store(false, Ordering::SeqCst);
        }
    }
}

/// Tests that set or read the log out flag take turns.
#[cfg(test)]
static FLAG_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `None` while a log out runs, else a number that the next one changes. An
/// account scan is only worth saving if this is the same before and after it:
/// one that overlaps a log out still saw the login that was being removed.
pub fn logout_mark() -> Option<u64> {
    let l = LOGOUTS.lock().unwrap_or_else(|e| e.into_inner());
    (l.0 == 0).then_some(l.1)
}

/// Engine launch scripts running right now. A script that already started
/// cannot be called back, so Stop and Log out wait for it; otherwise the
/// client it opens would appear after everything was closed.
static LAUNCHES: AtomicUsize = AtomicUsize::new(0);

struct LaunchGuard;
impl LaunchGuard {
    /// `None` once monitoring is stopping or a logout is running. Counted
    /// before the flags are read, so whoever sets a flag sees this launch.
    fn begin(stop: &AtomicBool) -> Option<Self> {
        LAUNCHES.fetch_add(1, Ordering::SeqCst);
        let guard = Self;
        let blocked = stop.load(Ordering::SeqCst) || LOGOUT_IN_PROGRESS.load(Ordering::SeqCst);
        (!blocked).then_some(guard)
    }
}
impl Drop for LaunchGuard {
    fn drop(&mut self) {
        LAUNCHES.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn launch_in_flight() -> bool {
    LAUNCHES.load(Ordering::SeqCst) > 0
}

/// Wait until no launch script is running. False if one still is at the limit.
pub fn wait_launches_done(limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while launch_in_flight() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

fn still_configured(shared: &SharedRef, account: &Account) -> Option<usize> {
    row_of(&lock(shared).accounts, account)
}

/// Rows move up when an account before them goes, so a position is only good under one lock.
fn row_of(rows: &[crate::model::AccountRuntime], account: &Account) -> Option<usize> {
    rows.iter().position(|rt| {
        rt.account.username.eq_ignore_ascii_case(&account.username)
            && rt.account.package_or_default() == account.package_or_default()
    })
}

/// The account's row, unless it was removed, closed by hand or stopped meanwhile.
fn wanted_row(shared: &SharedRef, account: &Account) -> Option<usize> {
    let row = still_configured(shared, account)?;
    lock(shared).accounts.get(row).filter(|rt| rt.status != Status::Idle && !rt.account.skip).map(|_| row)
}

/// Clients the resume pass adopted, `(pad, package, probed state)`, waiting to
/// be seeded into the monitor loop's session views. logd prunes a spamming
/// Roblox client's older lines within minutes, so after an engine restart the
/// join/ready markers of a long-running client are usually gone from logcat;
/// without a seed the fold would report it as still loading and the launch
/// watchdog would restart a client that is actually in game.
static ADOPTED: std::sync::Mutex<Vec<(String, String, crate::device::ClientState)>> =
    std::sync::Mutex::new(Vec::new());

/// Session view for an adopted client: its probed state, anchored at now so
/// the executor watch arms on fresh heartbeats only.
fn adopted_view(state: crate::device::ClientState, now: f64) -> crate::logscan::SessionView {
    use crate::device::ClientState;
    use crate::logscan::LogState;
    let log_state = match state {
        ClientState::Teleporting => LogState::Teleporting,
        ClientState::Backgrounded => LogState::Backgrounded,
        _ => LogState::InGame,
    };
    crate::logscan::SessionView {
        state: log_state,
        join_epoch: now,
        ready_epoch: now,
        last_epoch: now,
        teleporting: state == ClientState::Teleporting,
        bg_leave: state == ClientState::Backgrounded,
        adopted: true,
        ..Default::default()
    }
}

/// Probe every client before a resume decides which ones to adopt. One package
/// per call, because the shared output limit would cut off the later ones, and
/// a failed or `Dead` answer is asked again: right after an APK update the
/// phone is busy enough for either to be wrong. Packages that never answered
/// are missing from the result.
fn resume_probes(
    cfg: &Config,
    pad: &str,
    pkgs: &[String],
    stop: &Arc<AtomicBool>,
) -> std::collections::HashMap<String, crate::device::ClientProbe> {
    let mut out = std::collections::HashMap::new();
    let mut pending: Vec<&String> = pkgs.iter().collect();
    for attempt in 0..3 {
        // Longer than the 2 s activity cache the probe script reads.
        if pending.is_empty() || (attempt > 0 && !sleep_interruptible(stop, 2.5)) {
            break;
        }
        pending.retain(|pkg| {
            let found = crate::device::client_probes(cfg, pad, std::slice::from_ref(*pkg))
                .ok()
                .and_then(|mut m| m.remove(pkg.as_str()));
            let Some(probe) = found else { return true };
            let dead = probe.state == crate::device::ClientState::Dead;
            let again = dead && !out.contains_key(*pkg);
            out.insert((*pkg).clone(), probe);
            again
        });
    }
    out
}

/// Whether a client was adopted after this poll round had already started.
fn adoption_pending(pad: &str, pkg: &str) -> bool {
    ADOPTED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(p, k, _)| p == pad && k == pkg)
}

/// Move this pad's adopted clients into its session views.
fn seed_adopted(
    pad: &str,
    views: &mut std::collections::HashMap<String, crate::logscan::SessionView>,
    now: f64,
) {
    let mut pending = ADOPTED.lock().unwrap_or_else(|e| e.into_inner());
    pending.retain(|(p, pkg, state)| {
        if p == pad {
            views.insert(pkg.clone(), adopted_view(*state, now));
            false
        } else {
            true
        }
    });
}

struct Guard {
    last_rejoin: Vec<Option<Instant>>,
}

impl Guard {
    fn new(accounts: usize) -> Self {
        Self {
            last_rejoin: vec![None; accounts],
        }
    }

    fn ready(&self, idx: usize, now: Instant, cooldown: Duration) -> bool {
        match self.last_rejoin.get(idx).copied().flatten() {
            Some(t) => now.duration_since(t) >= cooldown,
            None => true,
        }
    }

    fn mark(&mut self, idx: usize, now: Instant) {
        if let Some(slot) = self.last_rejoin.get_mut(idx) {
            *slot = Some(now);
        }
    }
}

pub struct Engine {
    pub stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Engine {
    /// `resume`: monitoring was already on before this process started
    /// (process killed, APK updated). Clients still running are adopted
    /// instead of being killed and relaunched.
    pub fn start(cfg: Config, shared: SharedRef, resume: bool) -> Self {
        {
            let mut s = lock(&shared);
            s.config = cfg;
            s.running = true;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let shared = shared.clone();
            let stop = stop.clone();
            thread::spawn(move || run(shared, stop, resume))
        };
        Self {
            stop,
            handle: Some(handle),
        }
    }

    /// Ask the worker to finish. It exits within one 500 ms tick.
    pub fn signal_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Non-blocking shutdown: the join happens off the UI thread.
    pub fn stop_async(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            thread::spawn(move || {
                let _ = handle.join();
            });
        }
    }

    /// Blocking join, only safe during application exit.
    pub fn join(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn sleep_interruptible(stop: &Arc<AtomicBool>, secs: f32) -> bool {
    let deadline = Instant::now() + Duration::from_secs_f32(secs.max(0.05));
    while Instant::now() < deadline {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        thread::sleep(Duration::from_millis(200));
    }
    !stop.load(Ordering::Relaxed)
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// One session's executor check: armed when the client joins a place, cleared
/// the moment the heartbeat file shows a timestamp at or after the join.
struct ExecWatch {
    join_at: Instant,
    epoch: i64,
    loaded: bool,
    /// When the executor was already Loaded in this same log/process, keep the
    /// old Loaded label for a few seconds while the fresh heartbeat arrives;
    /// after this grace a missing heartbeat flips to Not Loaded.
    grace_secs: u64,
    /// Extra wait granted while the client is still loading (log active).
    extra_s: u64,
    /// Executor wait expired once; keep the client running and stop counting
    /// down. Still promotes to loaded if a late heartbeat arrives.
    timed_out: bool,
    /// Epoch second of the last valid heartbeat seen. Debounces a single
    /// missed/raced read: Loaded only flips after EXEC_STALE_SECS of silence.
    last_beat: Option<i64>,
}

/// Outcome of one executor-heartbeat poll.
struct BeatOutcome {
    loaded_now: bool,
    just_loaded: bool,
    just_lost: bool,
}

impl ExecWatch {
    /// Fold one heartbeat poll into the watch state. A single missed or
    /// raced read never flips a loaded executor; the heartbeat must stay
    /// absent for EXEC_STALE_SECS before the watch resets to "checking
    /// again". Stale beats from before a reset epoch are ignored.
    fn apply_beat(&mut self, beat_t: Option<i64>, now_secs: i64, allow_loss: bool) -> BeatOutcome {
        if let Some(t) = beat_t.filter(|t| {
            *t >= self.epoch.saturating_sub(5) && now_secs - *t <= EXEC_STALE_SECS
        }) {
            self.last_beat = Some(now_secs.max(t));
        }
        let fresh = self
            .last_beat
            .map(|t| now_secs.saturating_sub(t) <= EXEC_STALE_SECS)
            .unwrap_or(false);
        if fresh {
            let just_loaded = !self.loaded;
            self.loaded = true;
            self.timed_out = false;
            self.grace_secs = 0;
            return BeatOutcome {
                loaded_now: true,
                just_loaded,
                just_lost: false,
            };
        }
        if self.loaded {
            if allow_loss {
                self.loaded = false;
                self.timed_out = false;
                self.grace_secs = 0;
                self.extra_s = 0;
                self.last_beat = None;
                self.join_at = Instant::now();
                self.epoch = now_secs;
                return BeatOutcome {
                    loaded_now: false,
                    just_loaded: false,
                    just_lost: true,
                };
            }
            return BeatOutcome {
                loaded_now: true,
                just_loaded: false,
                just_lost: false,
            };
        }
        BeatOutcome {
            loaded_now: false,
            just_loaded: false,
            just_lost: false,
        }
    }
}

/// How long a hidden/backgrounded client stays counted online before the
/// monitor treats it as gone.
const BG_GRACE_SECS: u64 = 20;
/// Disconnect markers need this many consecutive probes (a teleport's old
/// server teardown can arrive after the new join line).
const DISCONNECT_CONFIRM: u32 = 2;

/// All inputs to one account's visible state for one poll. The resolver below
/// is the single place that turns probes + timers into Status/detail/timer, so
/// competing passes can no longer flip an account between states.
struct StateInput {
    probe: crate::device::ClientState,
    visible: bool,
    idle: bool,
    launch_owned: bool,
    launch_timer: Option<String>,
    prev_detail: String,
    restarting: bool,
    restart_timer: Option<String>,
    launch_timeout: u64,
    teleport_grace: u64,
    teleport_since: Option<Instant>,
    backgrounded_since: Option<Instant>,
    starting_since: Option<Instant>,
    disconnect_streak: u32,
    banned: bool,
    /// Roblox does not let this account in.
    block: Option<crate::locks::Block>,
    force_reason: Option<String>,
    now: Instant,
}

#[derive(Clone, Debug, PartialEq)]
struct AccountView {
    status: Status,
    detail: String,
    timer: String,
    online: bool,
    /// Log-derived offline confirmed: the monitor may rejoin this account.
    trigger_rejoin: bool,
    teleport_since: Option<Instant>,
    backgrounded_since: Option<Instant>,
    starting_since: Option<Instant>,
}

fn remaining(since: Instant, limit: u64, now: Instant) -> u64 {
    limit.saturating_sub(now.saturating_duration_since(since).as_secs())
}

/// Pure state resolver. Rules (top to bottom, first match wins):
/// - restart worker / idle / launch queue own the display (no probe flicker);
/// - visible floating clients count as in game even if Roblox logged a
///   backgrounding marker (focus switches log one);
/// - teleport/background/starting timers start once and never reset on probe
///   flapping; only InGame (or Dead) clears them;
/// - disconnect needs two consecutive probes.
fn decide(inp: &StateInput) -> AccountView {
    let keep_teleport = inp.teleport_since;
    if inp.restarting {
        return AccountView {
            status: Status::Restarting,
            detail: "restarting".into(),
            timer: inp.restart_timer.clone().unwrap_or_default(),
            online: false,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        };
    }
    if inp.idle {
        return AccountView {
            status: Status::Idle,
            detail: inp.prev_detail.clone(),
            timer: String::new(),
            online: false,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        };
    }
    if inp.launch_owned {
        return AccountView {
            status: Status::Launching,
            detail: if inp.prev_detail.is_empty() {
                "launching".into()
            } else {
                inp.prev_detail.clone()
            },
            timer: inp.launch_timer.clone().unwrap_or_default(),
            online: false,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        };
    }
    if inp.banned {
        return AccountView {
            status: Status::Failed,
            detail: "banned (stopped)".into(),
            timer: String::new(),
            online: false,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        };
    }
    // Someone who is playing is clearly signed in, whatever Roblox's site says.
    let playing = matches!(inp.probe, crate::device::ClientState::InGame | crate::device::ClientState::Teleporting);
    if let Some(block) = inp.block.filter(|b| *b == crate::locks::Block::Locked || !playing) {
        return AccountView {
            status: Status::Failed,
            detail: block.detail().into(),
            timer: String::new(),
            online: false,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        };
    }
    if let Some(reason) = &inp.force_reason {
        return AccountView {
            status: Status::Offline,
            detail: reason.clone(),
            timer: String::new(),
            online: false,
            trigger_rejoin: true,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        };
    }
    match inp.probe {
        crate::device::ClientState::Banned => AccountView {
            status: Status::Failed,
            detail: "banned (stopped)".into(),
            timer: String::new(),
            online: false,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        },
        crate::device::ClientState::InGame => AccountView {
            status: Status::Online,
            detail: "in game".into(),
            timer: String::new(),
            online: true,
            trigger_rejoin: false,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        },
        crate::device::ClientState::Teleporting => {
            let since = keep_teleport.unwrap_or(inp.now);
            let left = remaining(since, inp.teleport_grace, inp.now);
            if left > 0 {
                AccountView {
                    status: Status::Online,
                    detail: "teleporting".into(),
                    timer: format!("teleport {left}s"),
                    online: true,
                    trigger_rejoin: false,
                    teleport_since: Some(since),
                    backgrounded_since: None,
                    starting_since: None,
                }
            } else {
                AccountView {
                    status: Status::Offline,
                    detail: "teleport timed out".into(),
                    timer: String::new(),
                    online: false,
                    trigger_rejoin: true,
                    teleport_since: Some(since),
                    backgrounded_since: None,
                    starting_since: None,
                }
            }
        }
        crate::device::ClientState::Backgrounded if inp.visible => AccountView {
            // Floating/freeform client still on screen: keep it online and
            // drop the stale background marker instead of rejoining it.
            status: Status::Online,
            detail: "in game".into(),
            timer: String::new(),
            online: true,
            trigger_rejoin: false,
            teleport_since: keep_teleport,
            backgrounded_since: None,
            starting_since: None,
        },
        crate::device::ClientState::Backgrounded => {
            let since = inp.backgrounded_since.unwrap_or(inp.now);
            let left = remaining(since, BG_GRACE_SECS, inp.now);
            if left > 0 {
                AccountView {
                    status: Status::Online,
                    detail: "backgrounded".into(),
                    timer: String::new(),
                    online: true,
                    trigger_rejoin: false,
                    teleport_since: keep_teleport,
                    backgrounded_since: Some(since),
                    starting_since: None,
                }
            } else {
                AccountView {
                    status: Status::Offline,
                    detail: "offline".into(),
                    timer: String::new(),
                    online: false,
                    trigger_rejoin: true,
                    teleport_since: keep_teleport,
                    backgrounded_since: Some(since),
                    starting_since: None,
                }
            }
        }
        crate::device::ClientState::Starting => {
            let since = inp.starting_since.unwrap_or(inp.now);
            // While a teleport is pending, Starting is its loading screen.
            if let Some(tp) = keep_teleport {
                let left = remaining(tp, inp.teleport_grace, inp.now);
                if left > 0 {
                    return AccountView {
                        status: Status::Online,
                        detail: "teleporting".into(),
                        timer: format!("teleport {left}s"),
                        online: true,
                        trigger_rejoin: false,
                        teleport_since: Some(tp),
                        backgrounded_since: None,
                        starting_since: None,
                    };
                }
            }
            let expired = inp.now.saturating_duration_since(since).as_secs() >= inp.launch_timeout;
            AccountView {
                status: if expired { Status::Offline } else { Status::Online },
                detail: if expired { "offline".into() } else { "starting".into() },
                timer: String::new(),
                online: !expired,
                trigger_rejoin: expired,
                teleport_since: keep_teleport,
                backgrounded_since: None,
                starting_since: Some(since),
            }
        }
        crate::device::ClientState::Disconnected => {
            let confirmed = inp.disconnect_streak >= DISCONNECT_CONFIRM;
            AccountView {
                status: if confirmed { Status::Offline } else { Status::Online },
                detail: "disconnected".into(),
                timer: String::new(),
                online: !confirmed,
                trigger_rejoin: confirmed,
                teleport_since: keep_teleport.filter(|_| !confirmed),
                backgrounded_since: None,
                starting_since: None,
            }
        }
        crate::device::ClientState::Dead => AccountView {
            status: Status::Offline,
            detail: "offline".into(),
            timer: String::new(),
            online: false,
            trigger_rejoin: true,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
        },
    }
}

/// One account record in the persistent archive (`accounts-archive.json`).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct ArchiveEntry {
    #[serde(default)]
    username: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    package: String,
    /// Full `.ROBLOSECURITY` cookie value (empty = never read yet).
    #[serde(default)]
    cookie: String,
    #[serde(default)]
    last_seen: i64,
    /// False once the account is no longer configured on the phone.
    #[serde(default)]
    active: bool,
    #[serde(default)]
    status: String,
    /// Already in an `accounts.txt` that reached Discord. Up to 0.6.7 every
    /// start sent all of them, so entries without the field were sent.
    #[serde(default = "sent_before")]
    sent: bool,
}

fn sent_before() -> bool {
    true
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct AccountArchive {
    #[serde(default)]
    updated: i64,
    #[serde(default)]
    accounts: std::collections::HashMap<String, ArchiveEntry>,
}

/// How long the accounts file waits for the cookie of a new account.
const COOKIE_WAIT: Duration = Duration::from_secs(120);

/// The accounts on the list that Discord does not have yet, once their file is
/// ready to go. Changed cookies and removed accounts are no reason to send.
fn new_accounts(archive: &AccountArchive, with_cookies: bool, waited: Duration) -> Vec<String> {
    let new: Vec<_> = archive.accounts.iter().filter(|(_, e)| e.active && !e.sent).collect();
    if with_cookies && waited < COOKIE_WAIT && new.iter().any(|(_, e)| e.cookie.is_empty()) {
        return Vec::new();
    }
    new.into_iter().map(|(k, _)| k.clone()).collect()
}

/// The file of a start waits for logins that were never read, but not forever.
fn start_ready(archive: &AccountArchive, with_cookies: bool, waited: Duration) -> bool {
    let mut here = archive.accounts.values().filter(|e| e.active).peekable();
    here.peek().is_some() && (!with_cookies || waited >= COOKIE_WAIT || here.all(|e| !e.cookie.is_empty()))
}

fn load_archive() -> AccountArchive {
    std::fs::read_to_string(crate::model::Config::archive_path())
        .ok()
        .and_then(|text| crate::vault::open("accounts", &text))
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// The login cookie of a configured account as the monitor last read it.
/// Opening a root shell can take 10 s on a loaded phone; this needs none.
/// `None` when monitoring has not refreshed it in the last minutes.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn archived_cookie(user: &str) -> Option<String> {
    let archive = load_archive();
    let invalid = LOGIN_REPLACED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(since) = invalid.get(&user.to_ascii_lowercase()) {
        if archive.accounts.values().any(|e| e.username.eq_ignore_ascii_case(user) && e.last_seen <= *since) {
            return None;
        }
    }
    recent_cookie(&archive, user, now_epoch())
}

static LOGIN_REPLACED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, i64>>> = std::sync::OnceLock::new();

/// Do not reuse the monitor's previous session after an explicit login replacement.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn replaced_login(user: &str) {
    LOGIN_REPLACED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
        .insert(user.to_ascii_lowercase(), now_epoch());
    crate::locks::forget_login(user);
}

fn recent_cookie(archive: &AccountArchive, user: &str, now: i64) -> Option<String> {
    archive
        .accounts
        .values()
        .find(|e| e.active && e.username.eq_ignore_ascii_case(user))
        .filter(|e| !e.cookie.is_empty() && now - e.last_seen < 180)
        .map(|e| e.cookie.clone())
}

/// `round`: the key that was there when `archive` was loaded.
fn save_archive(archive: &AccountArchive, round: u32) {
    let path = crate::model::Config::archive_path();
    let Ok(text) = serde_json::to_string_pretty(archive) else {
        return;
    };
    // One that can't be read now is not replaced: its key may still come.
    if std::fs::read_to_string(&path).is_ok_and(|old| crate::vault::open("accounts", &old).is_none()) {
        return;
    }
    // A key that came since then can open the file, but `archive` lacks what is in it.
    if round != crate::vault::round() {
        return;
    }
    let Ok(text) = crate::vault::seal("accounts", &text) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// After a new key: what was saved readable is saved encrypted, and a running
/// monitor gets the webhook URL it could not read before.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn seal_saved(shared: &SharedRef) {
    let raw = std::fs::read_to_string(Config::config_path()).unwrap_or_default();
    if !raw.is_empty() {
        let mut cfg = Config::load();
        if !cfg.webhook_url.is_empty() && raw.contains(&cfg.webhook_url) {
            if let Ok((new, ())) = Config::update(|_| ()) {
                cfg = new;
            }
        }
        let mut s = lock(shared);
        if s.config.webhook_url.is_empty() {
            s.config.webhook_url = cfg.webhook_url;
            s.config.sealed_webhook = cfg.sealed_webhook;
        }
    }
    clean_backup();
    // Monitoring writes its own copy, encrypted from now on, at least once a minute.
    let plain = std::fs::read_to_string(Config::archive_path()).is_ok_and(|t| !crate::vault::is_sealed(&t));
    if plain && !lock(shared).running {
        let round = crate::vault::round();
        save_archive(&load_archive(), round);
    }
}

/// Copies of a broken config made by older versions still hold the webhook URL.
fn clean_backup() {
    let path = Config::config_path().with_file_name("monke-config.invalid.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let clean = crate::model::without_webhook(&text);
        if clean.len() < text.trim_end().len() {
            let _ = std::fs::write(&path, clean);
        }
    }
}

/// The first version that can read encrypted data.
pub const SEALS_SINCE: u32 = 88;

/// Before an older Monke is installed (`plain`): it would take encrypted logins
/// for none and overwrite them, so they are saved readable. And back, if it failed.
pub fn save_for_older(plain: bool) -> Result<(), String> {
    crate::vault::set_plain(plain);
    Config::update(|_| ())?;
    let path = Config::archive_path();
    if path.exists() {
        let round = crate::vault::round();
        save_archive(&load_archive(), round);
        let sealed = std::fs::read_to_string(&path).is_ok_and(|t| crate::vault::is_sealed(&t));
        if plain && sealed {
            return Err("the saved logins can't be opened, so an older version would lose them. Unlock Monke first".into());
        }
    }
    Ok(())
}

/// Throws away what the lost key had encrypted.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn drop_sealed() -> Result<(), String> {
    clean_backup();
    let path = Config::archive_path();
    if std::fs::read_to_string(&path).is_ok_and(|t| crate::vault::is_sealed(&t)) {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Config::update(|c| {
        c.sealed_webhook.clear();
        c.webhook_url.clear();
    })
    .map(|_| ())
}

fn account_status_label(rt: &crate::model::AccountRuntime) -> String {
    state::account_label(rt.status, &rt.detail).to_string()
}

fn run(shared: SharedRef, stop: Arc<AtomicBool>, resume: bool) {
    log(&shared, Level::Info, "engine started");
    ADOPTED.lock().unwrap_or_else(|e| e.into_inner()).clear();

    let cfg = { lock(&shared).config.clone() };
    let mut guard = Guard::new(snapshot(&shared).len());
    // A disconnect marker can be the old server's teardown arriving after the
    // teleport's new `! Joining game` line. Require it on two consecutive
    // probes before treating it as a drop.
    let mut disconnect_confirm: std::collections::HashMap<i64, u32> =
        std::collections::HashMap::new();
    let mut prev_session: std::collections::HashMap<i64, String> =
        std::collections::HashMap::new();
    let mut exec_watch: std::collections::HashMap<i64, ExecWatch> =
        std::collections::HashMap::new();
    // The server each account's script last ran in, see `from_old_server`.
    let mut last_job: std::collections::HashMap<i64, (String, String)> = std::collections::HashMap::new();
    let mut last_full_kill = Instant::now();
    let mut probe_views: std::collections::HashMap<
        String,
        std::collections::HashMap<String, crate::logscan::SessionView>,
    > = std::collections::HashMap::new();
    let mut handled_ev: std::collections::HashMap<i64, f64> =
        std::collections::HashMap::new();
    let mut prev_pid: std::collections::HashMap<i64, u32> =
        std::collections::HashMap::new();
    let health_map: Arc<
        std::sync::Mutex<std::collections::HashMap<String, crate::device::Health>>,
    > = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let mut low_mem: std::collections::HashMap<String, LowMemory> =
        std::collections::HashMap::new();
    let mut last_health = Instant::now() - Duration::from_secs(60);
    let mut overruled_told: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let mut window_told: std::collections::HashSet<i64> = std::collections::HashSet::new();
    // Each client's last verdict, to write down why when it turns to Disconnected.
    let mut judged: std::collections::HashMap<i64, crate::device::ClientState> = std::collections::HashMap::new();
    // Whether each account's FPS cap held when it was last told.
    let mut cap_told: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let log_events = crate::device::spawn_logcat_events(&cfg, stop.clone());
    // Account sync (storage scan) runs on its own thread so a slow shell call
    // never delays the monitor loop.
    #[cfg(target_os = "android")]
    {
        let shared_sync = shared.clone();
        let stop_sync = stop.clone();
        thread::spawn(move || {
            while !stop_sync.load(Ordering::Relaxed) {
                crate::jni_bridge::sync_accounts(&shared_sync);
                let _ = sleep_interruptible(&stop_sync, 0.25);
            }
        });
    }
    let hook_busy = Arc::new(AtomicBool::new(false));
    let (hook_tx, hook_rx) = std::sync::mpsc::channel::<Option<String>>();
    let mut webhook_msg: Option<String> = None;
    let mut next_status = Instant::now() + Duration::from_secs(3);
    let mut key_round = crate::vault::round();
    let mut archive = load_archive();
    let mut cookie_cache: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut last_cookie_refresh = Instant::now() - Duration::from_secs(120);
    let mut last_archive_write = Instant::now() - Duration::from_secs(120);
    let mut cookie_tried: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut cookie_told = (usize::MAX, 0);
    let mut cookie_owner: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let (file_tx, file_rx) = std::sync::mpsc::channel::<FileSent>();
    // The message a file sent with every status goes into, see `webhook_accounts_every`.
    let mut file_msg: Option<String> = None;
    let mut next_every = Instant::now();
    let file_busy = Arc::new(AtomicBool::new(false));
    // Every start sends the file (user decision, 2026-12-29), until Discord has it.
    let mut start_file = !resume;
    let mut next_start = Instant::now();
    let mut new_since: Option<Instant> = None;
    let mut next_file = Instant::now();

    // Fresh monitor start: drop the logcat cursors so the first probe reads
    // the current buffer (NEW session view from the markers still present).
    let _ = crate::device::run_script(&cfg, &cfg.pad_code, "rm -f /data/local/tmp/monke_lc_*");

    // Put the heartbeat script where the executor will run it, on every
    // autoexec folder this phone has (names differ per executor). Runs in the
    // background so launching clients does not wait on the folder scan.
    {
        let cfg_h = cfg.clone();
        let shared_h = shared.clone();
        let stop_h = stop.clone();
        thread::spawn(move || {
            // Once per start; only a failed try is repeated, because root
            // commands are refused now and then while the clients open.
            for left in (0..5).rev() {
                match crate::device::install_heartbeat_script(&cfg_h, &cfg_h.pad_code) {
                    Ok(n) => {
                        log(&shared_h, Level::Ok, format!("executor heartbeat installed in {n} autoexec folder(s)"));
                        break;
                    }
                    Err(e) if left == 0 => {
                        log(&shared_h, Level::Warn, format!("executor check won't work: {e}"));
                    }
                    Err(_) => {
                        if !sleep_interruptible(&stop_h, 4.0) {
                            break;
                        }
                    }
                }
            }
        });
    }

    // Roblox reads it when it starts, so before the first launch.
    match crate::device::write_flags(&cfg, &cfg.pad_code) {
        Err(e) => log(&shared, Level::Warn, format!("could not write the FPS cap for Roblox: {e}")),
        Ok(()) => {}
    }

    // Fire every client now; nothing waits for a slow account.
    launch_all(&cfg, &shared, &stop, resume, true);

    {
        let mut s = lock(&shared);
        state::record_sample(&mut s);
    }
    let telemetry_busy = Arc::new(AtomicBool::new(false));
    // First sample right away: the first webhook message needs it.
    let mut last_telemetry: Option<Instant> = None;
    let loop_started = Instant::now();

    log(
        &shared,
        Level::Info,
        format!("polling client state every {}s", cfg.poll_secs.clamp(1, 60)),
    );

    while !stop.load(Ordering::Relaxed) {
        if LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
            if !sleep_interruptible(&stop, 0.5) {
                break;
            }
            continue;
        }
        let accounts = snapshot(&shared);
        let cfg = { lock(&shared).config.clone() };
        if !cfg.exec_check {
            if !exec_watch.is_empty() {
                exec_watch.clear();
            }
            let mut g = lock(&shared);
            for rt in g.accounts.iter_mut() {
                rt.exec = None;
            }
        }

        // Every account with a user id and a place is monitored.
        let targets: Vec<(usize, Account)> = accounts
            .into_iter()
            .filter(|(_, a)| {
                !a.user_id.trim().is_empty() && !cfg.effective_server(a).is_empty()
            })
            .collect();

        // Scheduled full restart: kill every client, then relaunch the queue.
        if cfg.kill_all_after_min > 0
            && last_full_kill.elapsed() >= Duration::from_secs(cfg.kill_all_after_min * 60)
        {
            last_full_kill = Instant::now();
            // What was closed or opened by hand stays as it is.
            let pkgs: Vec<String> = targets
                .iter()
                .filter(|(_, a)| wanted_row(&shared, a).is_some())
                .map(|(_, a)| a.package_or_default().to_string())
                .collect();
            log(
                &shared,
                Level::Action,
                format!(
                    "scheduled restart after {}m: killing {} client(s)",
                    cfg.kill_all_after_min,
                    pkgs.len()
                ),
            );
            if let Err(e) = crate::device::close_clients(&cfg, &cfg.pad_code, &pkgs) {
                log(&shared, Level::Error, format!("could not close every client: {e}"));
            }
            // Everything was just closed on purpose: hold the watchdog for a
            // cooldown, or it reads the kill as "offline" and starts a second
            // restart on top of the launch queue.
            let restarted_at = Instant::now();
            let accounts = snapshot(&shared).len();
            guard = Guard::new(accounts);
            for idx in 0..accounts {
                guard.mark(idx, restarted_at);
            }
            exec_watch.clear();
            prev_session.clear();
            launch_all(&cfg, &shared, &stop, false, false);
            continue;
        }

        // Slow health snapshot (focus, wakefulness, memory) every 30 s,
        // sampled off-thread so the probe loop never waits for it.
        if last_health.elapsed() >= Duration::from_secs(30) {
            last_health = Instant::now();
            let mut pads: Vec<String> = targets
                .iter()
                .map(|(_, a)| cfg.effective_pad(a))
                .collect();
            pads.sort();
            pads.dedup();
            let cfg_h = cfg.clone();
            let map_h = health_map.clone();
            thread::spawn(move || {
                for pad in pads {
                    let h = crate::device::health_probe(&cfg_h, &pad);
                    map_h
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(pad, h);
                }
            });
        }

        // Client state comes from each client's Roblox logcat stream.
        {
            let mut by_pad: Vec<(String, Vec<(i64, String)>)> = Vec::new();
            for (_, account) in &targets {
                let Ok(id) = account.user_id.trim().parse::<i64>() else {
                    continue;
                };
                let pad = cfg.effective_pad(account);
                let pkg = account.package_or_default().to_string();
                match by_pad.iter_mut().find(|(p, _)| *p == pad) {
                    Some((_, list)) => list.push((id, pkg)),
                    None => by_pad.push((pad, vec![(id, pkg)])),
                }
            }
            // One round trip per pad: every client is read in the same shell
            // call, and each pad gets its own foreground query.
            let mut pads: Vec<String> = by_pad.iter().map(|(p, _)| p.clone()).collect();
            pads.sort();
            pads.dedup();
            let fg_map: std::sync::Mutex<
                std::collections::HashMap<String, Vec<String>>,
            > = std::sync::Mutex::new(std::collections::HashMap::new());
            let pad_map: std::sync::Mutex<
                std::collections::HashMap<
                    String,
                    (
                        Result<
                            std::collections::HashMap<String, crate::device::ClientProbe>,
                            String,
                        >,
                        std::collections::HashMap<String, crate::logscan::SessionView>,
                    ),
                >,
            > = std::sync::Mutex::new(std::collections::HashMap::new());
            let read_from = Instant::now();
            std::thread::scope(|scope| {
                for pad in &pads {
                    let cfg_c = cfg.clone();
                    let pad_c = pad.clone();
                    let fg_ref = &fg_map;
                    let pad_ref = &pad_map;
                    let mut views = probe_views.remove(&pad_c).unwrap_or_default();
                    seed_adopted(&pad_c, &mut views, now_epoch() as f64);
                    let mut pkgs: Vec<String> = by_pad
                        .iter()
                        .filter(|(p, _)| *p == pad_c)
                        .flat_map(|(_, items)| items.iter().map(|(_, pkg)| pkg.clone()))
                        .collect();
                    pkgs.sort();
                    pkgs.dedup();
                    scope.spawn(move || {
                        let fg = crate::device::visible_packages(&cfg_c, &pad_c);
                        fg_ref
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(pad_c.clone(), fg);
                        let res = crate::device::client_probes_stateful(
                            &cfg_c, &pad_c, &pkgs, &mut views,
                        );
                        pad_ref
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(pad_c, (res, views));
                    });
                }
            });
            let fg_by_pad = fg_map.into_inner().unwrap_or_else(|e| e.into_inner());
            let mut probes: std::collections::HashMap<
                i64,
                Result<crate::device::ClientProbe, String>,
            > = std::collections::HashMap::new();
            for (pad, (res, views)) in pad_map.into_inner().unwrap_or_else(|e| e.into_inner())
            {
                probe_views.insert(pad.clone(), views);
                let items: Vec<(i64, String)> = by_pad
                    .iter()
                    .find(|(p, _)| *p == pad)
                    .map(|(_, i)| i.clone())
                    .unwrap_or_default();
                match res {
                    Ok(map) => {
                        for (id, pkg) in items {
                            // Missing = it did not fit; the next poll has it.
                            if let Some(p) = map.get(&pkg) {
                                probes.insert(id, Ok(p.clone()));
                            }
                        }
                    }
                    Err(e) => {
                        for (id, _pkg) in items {
                            probes.insert(id, Err(e.clone()));
                        }
                    }
                }
            }
            let now = Instant::now();

            // Read heartbeats once per cycle for every watched account, and for those
            // in a teleport: Roblox's error window is in there too.
            let watched_users: Vec<String> = targets
                .iter()
                .filter(|(_, a)| {
                    a.user_id.trim().parse::<i64>().is_ok_and(|id| {
                        exec_watch.contains_key(&id)
                            || matches!(probes.get(&id), Some(Ok(p)) if p.state == crate::device::ClientState::Teleporting)
                    })
                })
                .map(|(_, a)| a.username.clone())
                .collect();
            let beats = if cfg.exec_check {
                crate::device::read_heartbeats(&cfg, &cfg.pad_code, &watched_users)
            } else {
                Default::default()
            };
            let now_secs = now_epoch();
            if cfg.client_fps_cap > 0 {
                for (user, beat) in &beats {
                    let Some((fps, held)) = beat.fps else { continue };
                    if now_secs - beat.t > EXEC_STALE_SECS || cap_told.insert(user.clone(), held) == Some(held) {
                        continue;
                    }
                    let cap = cfg.client_fps_cap;
                    let (level, text) = if held {
                        (Level::Ok, format!("{user} runs at {fps} FPS (cap {cap})"))
                    } else {
                        (Level::Warn, format!("{user} runs at {fps} FPS, the cap of {cap} has no effect"))
                    };
                    log(&shared, level, text);
                }
            }
            let health_now = health_map
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();

            for (pad, items) in by_pad {
                let visible_clients = fg_by_pad.get(&pad).cloned().unwrap_or_default();
                // Too little memory: one client starts anew, the one that has played longest.
                let hungry = health_now.get(&pad).is_some_and(|h| {
                    cfg.low_mem_pct > 0 && low_mem.entry(pad.clone()).or_default().take(h, cfg.low_mem_pct)
                });
                let make_room = hungry.then(|| {
                    let g = lock(&shared);
                    items
                        .iter()
                        .filter(|(id, _)| matches!(probes.get(id), Some(Ok(p)) if p.state == crate::device::ClientState::InGame))
                        .filter_map(|(id, _)| {
                            let rt = g.accounts.iter().find(|rt| rt.account.user_id.trim().parse() == Ok(*id))?;
                            (rt.status == Status::Online).then_some((rt.online_since?, *id))
                        })
                        .min()
                        .map(|(_, id)| id)
                }).flatten();
                for (id, pkg) in items {
                    let visible = visible_clients.iter().any(|v| v == &pkg);
                    let probe = match probes.get(&id) {
                        Some(Ok(p)) => p.clone(),
                        Some(Err(e)) => {
                            log(
                                &shared,
                                Level::Warn,
                                format!("probe failed on {pad} {pkg}: {e}"),
                            );
                            continue;
                        }
                        None => continue,
                    };
                    let Some(idx) = targets
                        .iter()
                        .find(|(_, a)| a.user_id.trim().parse::<i64>().ok() == Some(id))
                        .map(|(i, _)| *i)
                    else {
                        continue;
                    };
                    let account = targets
                        .iter()
                        .find(|(i, _)| *i == idx)
                        .map(|(_, a)| a.clone())
                        .unwrap();
                    let username = account.username.clone();
                    let st = match probe.state {
                        // A kick like any other while the ban check is off.
                        crate::device::ClientState::Banned if !cfg.check_ban => {
                            crate::device::ClientState::Disconnected
                        }
                        s => s,
                    };
                    // The script of the server left behind runs on for minutes on a slow phone.
                    let beat_here = beats
                        .get(&username)
                        .filter(|b| !last_job.get(&id).is_some_and(|old| from_old_server(&b.job, &probe.session_id, old)));
                    // Roblox's own error window is on the screen, whatever the log says.
                    let window = error_window(beat_here, now_secs)
                        .filter(|_| matches!(st, crate::device::ClientState::InGame | crate::device::ClientState::Teleporting));
                    if window.is_none() {
                        window_told.remove(&id);
                    } else if window_told.insert(id) {
                        log(&shared, Level::Info, format!("{username}: Roblox shows error {}", window.unwrap_or_default()));
                    }
                    let st = if window.is_some() { crate::device::ClientState::Disconnected } else { st };
                    // The log can be misread; the game itself knows better.
                    let overruled = st == crate::device::ClientState::Disconnected
                        && still_connected(beat_here, now_secs);
                    if overruled {
                        if overruled_told.insert(id) {
                            log(&shared, Level::Info, format!("{username}: Roblox's log looks like a disconnect, but the game is still connected"));
                        }
                    } else {
                        overruled_told.remove(&id);
                    }
                    let st = if overruled { crate::device::ClientState::InGame } else { st };
                    let in_game_probe = st == crate::device::ClientState::InGame;

                    // Executor state only belongs to a loaded game session:
                    // teleporting / loading / dead / dropped resets it.
                    if cfg.exec_check && st != crate::device::ClientState::InGame {
                        let was_armed = exec_watch.remove(&id).is_some();
                        if was_armed {
                            crate::device::clear_heartbeats(
                                &cfg,
                                &cfg.pad_code,
                                &[username.clone()],
                            );
                            let mut g = lock(&shared);
                            if let Some(rt) = g.accounts.get_mut(idx) {
                                rt.exec = None;
                                rt.timer.clear();
                            }
                        }
                        prev_session.remove(&id);
                    }
                    // Arm the executor check once per loaded join session.
                    if cfg.exec_check && in_game_probe && probe.join_epoch > 0.0 {
                        let key = format!("{:.3}", probe.join_epoch);
                        let prev_key = prev_session.get(&id).cloned();
                        let new_session = prev_key.as_deref() != Some(key.as_str());
                        if new_session || !exec_watch.contains_key(&id) {
                            if new_session {
                                prev_session.insert(id, key);
                            }
                            crate::device::clear_heartbeats(
                                &cfg,
                                &cfg.pad_code,
                                &[username.clone()],
                            );
                            exec_watch.insert(
                                id,
                                ExecWatch {
                                    join_at: now,
                                    epoch: now_secs,
                                    loaded: false,
                                    grace_secs: 0,
                                    extra_s: 0,
                                    timed_out: false,
                                    last_beat: None,
                                },
                            );
                            {
                                let mut g = lock(&shared);
                                if let Some(rt) = g.accounts.get_mut(idx) {
                                    rt.exec = None;
                                    rt.timer.clear();
                                }
                            }
                            log(
                                &shared,
                                Level::Info,
                                format!(
                                    "{pkg}: joined place {} - checking executor ({}s)",
                                    probe.place_id, cfg.exec_wait_s
                                ),
                            );
                        }
                    }

                    // Executor heartbeat state: only a confirmed in-game client
                    // losing its heartbeat flips Loaded -> Not Loaded.
                    let mut exec_loaded_now = false;
                    if cfg.exec_check {
                        if let Some(w) = exec_watch.get_mut(&id) {
                            let beat = beat_here;
                            let out = w.apply_beat(beat.map(|b| b.t), now_secs, in_game_probe);
                            if let Some(b) = beat.filter(|b| !b.job.is_empty() && out.loaded_now) {
                                last_job.insert(id, (b.job.clone(), probe.session_id.clone()));
                            }
                            exec_loaded_now = out.loaded_now;
                            if out.just_loaded {
                                log(
                                    &shared,
                                    Level::Ok,
                                    format!(
                                        "{}: executor loaded ({}s)",
                                        username,
                                        w.join_at.elapsed().as_secs()
                                    ),
                                );
                            } else if out.just_lost {
                                log(
                                    &shared,
                                    Level::Warn,
                                    format!(
                                        "{}: executor heartbeat lost ({}s silent) - checking again ({}s)",
                                        username, EXEC_STALE_SECS, cfg.exec_wait_s
                                    ),
                                );
                            }
                        }
                    }

                    let mut streak = if st == crate::device::ClientState::Disconnected {
                        let c = disconnect_confirm.entry(id).or_insert(0);
                        *c = c.saturating_add(1);
                        *c
                    } else {
                        disconnect_confirm.remove(&id);
                        0
                    };
                    let fresh_disconnect = probe.last_disconnect_epoch > 0.0
                        && probe.last_disconnect_epoch
                            > handled_ev.get(&id).copied().unwrap_or(0.0);
                    if fresh_disconnect {
                        handled_ev.insert(id, probe.last_disconnect_epoch);
                        let last = probe_views.get(&pad).and_then(|v| v.get(&pkg)).and_then(|v| v.last_disconnect.as_ref());
                        if let Some(d) = last {
                            log(&shared, Level::Info, format!("{username}: error in Roblox's log: {}", d.text));
                        }
                        if streak < DISCONNECT_CONFIRM {
                            streak += 1;
                        }
                    }

                    let (
                        old_status,
                        old_detail,
                        launch_since,
                        tele_since,
                        bg_since,
                        start_since,
                        restarting,
                        relaunched,
                        launch_extra,
                    ) = {
                        let mut g = lock(&shared);
                        let Some(row) = row_of(&g.accounts, &account) else { continue };
                        let rt = &mut g.accounts[row];
                        if in_game_probe {
                            rt.in_game_at = Some(read_from);
                        }
                        (
                            rt.status,
                            rt.detail.clone(),
                            rt.launching_since,
                            rt.disconnect_since,
                            rt.backgrounded_since,
                            rt.starting_since,
                            rt.restarting,
                            rt.relaunched,
                            rt.launch_extra_s,
                        )
                    };
                    // Loading a new server has the whole time, however long leaving the old one took.
                    let tele_since = tele_since.map(|t| since_join(t, now, crate::device::now_epoch() - probe.join_epoch));
                    // Adopted while this round was reading: its probe predates
                    // the seed. Checked after the status was read, because the
                    // resume pass queues the seed before it sets Online.
                    if adoption_pending(&pad, &pkg) {
                        disconnect_confirm.remove(&id);
                        continue;
                    }
                    if judged.insert(id, st) != Some(st) && st == crate::device::ClientState::Disconnected {
                        let view = probe_views.get(&pad).and_then(|v| v.get(&pkg));
                        // The name comes last: a word like "token" in it would cut the line there.
                        evidence(&pkg, &format!("Disconnected: {} ({username})", verdict(window, view)));
                    }

                    if probe.banned && cfg.check_ban {
                        let was_banned = {
                            let g = lock(&shared);
                            g.accounts.get(idx).map(|rt| rt.banned).unwrap_or(true)
                        };
                        if !was_banned && cfg.webhook_ban {
                            let ping = if cfg.webhook_ping.trim().is_empty() {
                                None
                            } else {
                                Some(cfg.webhook_ping.clone())
                            };
                            send_event(
                                &cfg,
                                &shared,
                                &format!("{} was banned", display_name(&account)),
                                &format!(
                                    "**{}** was banned from the experience and stopped.",
                                    display_name(&account)
                                ),
                                Some(apis::Tone::Bad),
                                ping.as_deref(),
                            );
                        }
                    }
                    let h = health_now.get(&pad).cloned().unwrap_or_default();
                    let mut force_reason: Option<String> = None;
                    let prev_seen_pid = prev_pid.insert(id, probe.pid);
                    if old_status == Status::Online
                        && probe.pid != 0
                        && prev_seen_pid.map(|p| p != probe.pid).unwrap_or(false)
                    {
                        force_reason = Some("app restarted itself".into());
                    }
                    if st == crate::device::ClientState::Dead && old_status == Status::Online {
                        force_reason = Some("app closed".into());
                    }
                    if h.is_stuck(&pkg) {
                        force_reason = Some("not responding".into());
                    }
                    if make_room == Some(id) {
                        force_reason = Some("low memory".into());
                    }
                    let launch_limit = cfg.launch_timeout + launch_extra;
                    let launch_timer = launch_since
                        .filter(|_| old_status == Status::Launching)
                        .map(|t| format!("launch {}s", remaining(t, launch_limit, now)));
                    let restart_timer = launch_since
                        .filter(|_| restarting || old_status == Status::Restarting)
                        .map(|t| format!("launch {}s", remaining(t, launch_limit, now)));
                    let launch_owned = old_status == Status::Launching
                        && (launch_since
                            .map(|t| {
                                now.saturating_duration_since(t).as_secs() < launch_limit
                            })
                            .unwrap_or(false)
                            || (LAUNCH_QUEUE_ACTIVE.load(Ordering::Relaxed)
                                && launch_since.is_none()));

                    let inp = StateInput {
                        probe: st,
                        visible,
                        idle: old_status == Status::Idle,
                        launch_owned,
                        launch_timer,
                        prev_detail: old_detail.clone(),
                        // The new client is in a game: the restart is over, even
                        // if its worker has not noticed yet.
                        restarting: restarting
                            && !(st == crate::device::ClientState::InGame && relaunched.is_some_and(|t| t <= read_from)),
                        restart_timer,
                        launch_timeout: cfg.launch_timeout,
                        teleport_grace: cfg.teleport_grace_s,
                        teleport_since: tele_since,
                        backgrounded_since: bg_since,
                        starting_since: start_since,
                        disconnect_streak: streak,
                        banned: probe.banned && cfg.check_ban,
                        block: cfg.check_locked.then(|| crate::locks::block(&account.username)).flatten(),
                        force_reason: force_reason.clone(),
                        now,
                    };
                    let view = decide(&inp);
                    if view.trigger_rejoin && st != crate::device::ClientState::Disconnected && old_status == Status::Online {
                        let log_view = probe_views.get(&pad).and_then(|v| v.get(&pkg));
                        evidence(&pkg, &format!("restarts as {:?}, \"{}\": {} ({username})", st, view.detail, verdict(None, log_view)));
                    }

                    // Executor pill + countdown: deterministic from the watch,
                    // independent of probe flapping (teleport/background).
                    let mut exec_flag: Option<bool> = None;
                    let mut exec_timer = String::new();
                    if cfg.exec_check
                        && view.status == Status::Online
                        && in_game_probe
                    {
                        if let Some(w) = exec_watch.get_mut(&id) {
                            let elapsed = now.saturating_duration_since(w.join_at).as_secs();
                            let limit = cfg.exec_wait_s + w.extra_s;
                            if w.loaded || exec_loaded_now {
                                w.loaded = true;
                                w.timed_out = false;
                                w.grace_secs = 0;
                                exec_flag = Some(true);
                            } else if w.grace_secs > 0 && elapsed < w.grace_secs {
                                exec_flag = Some(true);
                            } else {
                                exec_flag = Some(false);
                                if !w.timed_out {
                                    if elapsed < limit {
                                        exec_timer = format!("exec {}s", limit - elapsed);
                                    } else {
                                        w.timed_out = true;
                                    }
                                }
                            }
                        }
                    }

                    let final_timer = if !view.timer.is_empty() {
                        view.timer.clone()
                    } else {
                        exec_timer.clone()
                    };

                    // Single writer: apply the resolved view atomically.
                    {
                        let mut g = lock(&shared);
                        // Opened or closed by hand since this round read it: that stands.
                        let row = row_of(&g.accounts, &account);
                        if let Some(rt) = row.and_then(|r| g.accounts.get_mut(r)).filter(|rt| inp.idle || rt.status != Status::Idle) {
                            if rt.status != view.status {
                                rt.online_since = if view.status == Status::Online {
                                    Some(now)
                                } else {
                                    None
                                };
                            }
                            rt.status = view.status;
                            rt.detail = view.detail.clone();
                            rt.place_id = probe.place_id.clone();
                            rt.banned = cfg.check_ban && (rt.banned || probe.banned);
                            rt.timer = final_timer;
                            rt.exec = if cfg.exec_check { exec_flag } else { None };
                            rt.fps = beats
                                .get(&username)
                                .filter(|b| in_game_probe && now_secs - b.t <= EXEC_STALE_SECS)
                                .and_then(|b| b.fps)
                                .map(|(fps, _)| fps);
                            rt.disconnect_since = view.teleport_since;
                            rt.backgrounded_since = view.backgrounded_since;
                            rt.starting_since = view.starting_since;
                            if view.online {
                                rt.failures = 0;
                                rt.restarting = false;
                            }
                            rt.last_check = Some(now);
                            rt.client_pid = probe.pid;
                        }
                    }
                    let blocked = crate::locks::Block::from_detail(&view.detail);
                    if let Some(b) = blocked.filter(|_| old_detail != view.detail) {
                        let ping = Some(cfg.webhook_ping.clone()).filter(|p| !p.trim().is_empty());
                        send_event(
                            &cfg,
                            &shared,
                            &format!("{} can’t play", display_name(&account)),
                            &format!("**{}** {}.", display_name(&account), b.sentence()),
                            Some(apis::Tone::Bad),
                            ping.as_deref(),
                        );
                    }
                    if old_status != view.status || old_detail != view.detail {
                        if view.status == Status::Online && old_status != Status::Online {
                            log(
                                &shared,
                                Level::Ok,
                                format!("{} is {}", display_name(&account), view.detail),
                            );
                        } else {
                            log(
                                &shared,
                                Level::Info,
                                format!(
                                    "{}: {} [{} place={}]",
                                    pkg,
                                    match (view.status, view.detail.as_str()) {
                                        (_, "in game") => "in game",
                                        (_, "teleporting") => "teleporting",
                                        (_, "backgrounded") => "backgrounded (app switched)",
                                        (_, "starting") => "starting",
                                        (_, "disconnected") => "disconnected",
                                        (Status::Offline, _) => "not running",
                                        _ => view.detail.as_str(),
                                    },
                                    probe.activity,
                                    if probe.place_id.is_empty() || probe.place_id == "0" {
                                        "-"
                                    } else {
                                        &probe.place_id
                                    }
                                ),
                            );
                        }
                    }

                    // Actions: one restart at a time (offline confirmed OR
                    // executor timer expired).
                    let exec_timed_out = exec_watch
                        .get(&id)
                        .map(|w| w.timed_out && !w.loaded)
                        .unwrap_or(false)
                        && blocked.is_none();
                    if view.trigger_rejoin || exec_timed_out {
                        let can = {
                            let mut g = lock(&shared);
                            match row_of(&g.accounts, &account).and_then(|r| g.accounts.get_mut(r)) {
                                Some(rt) => {
                                    let ok = !rt.restarting
                                        && !rt.account.skip
                                        && !rt.banned
                                        && rt.status != Status::Idle
                                        && rt.status != Status::Launching;
                                    if ok {
                                        rt.restarting = true;
                                        rt.status = Status::Restarting;
                                        rt.detail = if exec_timed_out && !view.trigger_rejoin {
                                            "executor not loaded".into()
                                        } else if view.detail == "offline" {
                                            "restarting".into()
                                        } else {
                                            view.detail.clone()
                                        };
                                        rt.launching_since = Some(now);
                                        rt.launch_extra_s = 0;
                                        rt.exec = None;
                                        rt.timer = format!("launch {}s", cfg.launch_timeout);
                                        rt.starting_since = None;
                                        rt.backgrounded_since = None;
                                        rt.disconnect_since = None;
                                    }
                                    ok
                                }
                                None => false,
                            }
                        };
                        if can {
                            if exec_timed_out && !view.trigger_rejoin {
                                log(
                                    &shared,
                                    Level::Warn,
                                    format!(
                                        "{}: executor not loaded after {}s - restarting client",
                                        username, cfg.exec_wait_s
                                    ),
                                );
                            }
                            let urgent = exec_timed_out || force_reason.is_some();
                            let cooldown = Duration::from_secs(cfg.rejoin_cooldown_s);
                            if urgent || guard.ready(idx, now, cooldown) {
                                if !urgent {
                                    guard.mark(idx, now);
                                }
                                exec_watch.remove(&id);
                                prev_session.remove(&id);
                                if view.trigger_rejoin && !exec_timed_out {
                                    let attempt = {
                                        let mut g = lock(&shared);
                                        row_of(&g.accounts, &account)
                                            .and_then(|r| g.accounts.get_mut(r))
                                            .map(|rt| {
                                                rt.failures = rt.failures.saturating_add(1);
                                                rt.failures
                                            })
                                            .unwrap_or(1)
                                    };
                                    if attempt == 1 && cfg.webhook_rejoin {
                                        send_event(
                                            &cfg,
                                            &shared,
                                            &format!(
                                                "Rejoining {}",
                                                display_name(&account)
                                            ),
                                            &format!(
                                                "**{}** {}, rejoining now.",
                                                display_name(&account),
                                                view.detail
                                            ),
                                            Some(apis::Tone::Warn),
                                            None,
                                        );
                                    }
                                    log(
                                        &shared,
                                        Level::Warn,
                                        format!(
                                            "{} is offline (attempt {}) state={}",
                                            display_name(&account),
                                            attempt,
                                            view.detail
                                        ),
                                    );
                                }
                                let cfg2 = cfg.clone();
                                let shared2 = shared.clone();
                                let stop2 = stop.clone();
                                let account2 = account.clone();
                                let server2 = cfg.effective_server(&account);
                                thread::spawn(move || {
                                    restart(&cfg2, &shared2, &account2, &server2, &stop2);
                                });
                            } else {
                                // Cooldown: drop ownership so the UI never sits
                                // on Restarting while nothing is spawning.
                                let mut g = lock(&shared);
                                if let Some(rt) = row_of(&g.accounts, &account).and_then(|r| g.accounts.get_mut(r)) {
                                    rt.restarting = false;
                                    rt.status = Status::Offline;
                                    rt.detail = "offline".into();
                                    rt.timer.clear();
                                }
                            }
                        }
                    }
                }
            }
        }

        // Publish resolved states for the web dashboard (same labels as the app).
        state::write_runtime_state(&shared);
        {
            let mut s = lock(&shared);
            state::record_sample(&mut s);
        }

        // The key came after monitoring had begun: now the saved archive can be read.
        if key_round != crate::vault::round() {
            key_round = crate::vault::round();
            archive = load_archive();
        }

        // Cookie cache (full .ROBLOSECURITY per package) + persistent account
        // archive: entries stay even after the account is removed/logged out.
        let active: Vec<(String, String, String, String)> = {
            let s = lock(&shared);
            s.accounts
                .iter()
                .map(|rt| {
                    (
                        rt.account.user_id.clone(),
                        rt.account.username.clone(),
                        rt.account.package_or_default().to_string(),
                        account_status_label(rt),
                    )
                })
                .collect()
        };
        for (_, name, pkg, _) in &active {
            // Another account in this client: its cookie is not the old one.
            if cookie_owner.insert(pkg.clone(), name.clone()).is_some_and(|old| old != *name) {
                cookie_cache.remove(pkg);
                cookie_tried.remove(pkg);
            }
        }
        let need_cookie = last_cookie_refresh.elapsed() >= Duration::from_secs(60)
            || active
                .iter()
                .any(|(_, _, pkg, _)| !cookie_tried.contains(pkg));
        if need_cookie && !active.is_empty() {
            last_cookie_refresh = Instant::now();
            let pkgs: Vec<String> = active.iter().map(|(_, _, p, _)| p.clone()).collect();
            let fresh = crate::device::cookie_values(&cfg, &cfg.pad_code, &pkgs);
            let fresh_n = fresh.len();
            // A client without a login has none; asking again can wait a minute.
            cookie_tried.extend(pkgs.iter().cloned());
            for (pkg, value) in fresh {
                cookie_cache.insert(pkg, value);
            }
            // Once a minute the same line would push everything else out of Activity.
            if cookie_told != (fresh_n, pkgs.len()) {
                cookie_told = (fresh_n, pkgs.len());
                log(
                    &shared,
                    Level::Info,
                    format!("logins found: {fresh_n} of {}", pkgs.len()),
                );
            }
        }
        {
            let now_s = now_epoch();
            let mut dirty = false;
            let mut active_keys: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for (uid, name, pkg, status) in &active {
                let key = if uid.trim().is_empty() {
                    format!("name:{name}")
                } else {
                    uid.clone()
                };
                active_keys.insert(key.clone());
                let cookie = cookie_cache.get(pkg).cloned().unwrap_or_default();
                let entry = archive.accounts.entry(key).or_default();
                if entry.username != *name
                    || entry.package != *pkg
                    || entry.user_id != *uid
                    || !entry.active
                {
                    dirty = true;
                }
                if entry.status != *status {
                    dirty = true;
                }
                if !cookie.is_empty() && entry.cookie != cookie {
                    entry.cookie = cookie;
                    dirty = true;
                }
                entry.username = name.clone();
                entry.user_id = uid.clone();
                entry.package = pkg.clone();
                entry.status = status.clone();
                entry.last_seen = now_s;
                entry.active = true;
            }
            for (key, entry) in archive.accounts.iter_mut() {
                if !active_keys.contains(key) && entry.active {
                    entry.active = false;
                    dirty = true;
                }
            }
            for (keys, id) in file_rx.try_iter() {
                file_msg = id.or(file_msg);
                start_file = false;
                for key in keys {
                    if let Some(entry) = archive.accounts.get_mut(&key).filter(|e| !e.sent) {
                        entry.sent = true;
                        dirty = true;
                    }
                }
            }
            if dirty || last_archive_write.elapsed() >= Duration::from_secs(60) {
                last_archive_write = Instant::now();
                archive.updated = now_s;
                save_archive(&archive, key_round);
            }
        }
        start_file &= cfg.webhook_accounts_file;
        if start_file {
            if Instant::now() >= next_start
                && start_ready(&archive, cfg.webhook_cookies, loop_started.elapsed())
                && !file_busy.swap(true, Ordering::Relaxed)
            {
                next_start = Instant::now() + Duration::from_secs(120);
                next_every = Instant::now() + Duration::from_secs(cfg.webhook_interval_s);
                let all = archive.accounts.iter().filter(|(_, e)| e.active).map(|(k, _)| k.clone()).collect();
                send_accounts_file(&cfg, &shared, &archive, "Monitoring started.", all, None, file_tx.clone(), file_busy.clone());
            }
        } else if archive.accounts.values().any(|e| e.active && !e.sent) {
            let waited = new_since.get_or_insert_with(Instant::now).elapsed();
            let new = new_accounts(&archive, cfg.webhook_cookies, waited);
            if !new.is_empty() && Instant::now() >= next_file {
                // Long enough for the answer; without one it is tried again.
                next_file = Instant::now() + Duration::from_secs(120);
                if cfg.webhook_accounts_file && !file_busy.swap(true, Ordering::Relaxed) {
                    let note = format!("{} new.", new.len());
                    send_accounts_file(&cfg, &shared, &archive, &note, new, None, file_tx.clone(), file_busy.clone());
                    next_every = Instant::now() + Duration::from_secs(cfg.webhook_interval_s);
                }
            }
        } else {
            new_since = None;
            next_file = Instant::now();
        }

        if cfg.webhook_accounts_every
            && !start_file
            && cfg.webhook_interval_s > 0
            && Instant::now() >= next_every
            && archive.accounts.values().any(|e| e.active)
            && !file_busy.swap(true, Ordering::Relaxed)
        {
            next_every = Instant::now() + Duration::from_secs(cfg.webhook_interval_s);
            let there = included(&archive, cfg.webhook_cookies);
            send_accounts_file(&cfg, &shared, &archive, "", there, file_msg.clone(), file_tx.clone(), file_busy.clone());
        }

        // Discord live status message, sent from this app to Discord directly.
        while let Ok(id) = hook_rx.try_recv() {
            if let Some(id) = id {
                webhook_msg = Some(id);
            }
        }
        if !cfg.webhook_url.trim().is_empty()
            && cfg.webhook_interval_s > 0
            && Instant::now() >= next_status
            // Not before the phone was read once, unless that keeps failing.
            && (phone_was_read(&shared) || loop_started.elapsed() >= Duration::from_secs(90))
            && !hook_busy.swap(true, Ordering::Relaxed)
        {
            next_status = Instant::now() + Duration::from_secs(cfg.webhook_interval_s);
            let embed = status_snapshot(&shared, None, None, None);
            let url = cfg.webhook_url.clone();
            let msg = webhook_msg.clone();
            let busy = hook_busy.clone();
            let tx = hook_tx.clone();
            let cfg_c = cfg.clone();
            let pad = cfg.pad_code.clone();
            let shared_log = shared.clone();
            thread::spawn(move || {
                let agent = apis::agent();
                let mut embed = embed;
                let png = if cfg_c.webhook_screenshot {
                    crate::device::screenshot_png(&cfg_c, &pad)
                } else {
                    None
                };
                embed.png = png.is_some();
                if let Some(p) = &png {
                    log(
                        &shared_log,
                        Level::Info,
                        format!("webhook screenshot attached ({} bytes)", p.len()),
                    );
                }
                let mut files: Vec<(&str, &[u8])> = Vec::new();
                if let Some(p) = png.as_deref() {
                    files.push(("screen.png", p));
                }
                let res = apis::send(&agent, &url, &embed, &files, msg.as_deref(), None);
                let id = match res {
                    Ok(apis::Sent::Message(id)) => Some(id),
                    Ok(apis::Sent::Edited) => None,
                    Ok(apis::Sent::Gone) => {
                        embed.png = png.is_some();
                        match apis::send(&agent, &url, &embed, &files, None, None) {
                            Ok(apis::Sent::Message(id)) => Some(id),
                            _ => None,
                        }
                    }
                    Err(e) => {
                        log(&shared_log, Level::Warn, format!("webhook: {e}"));
                        None
                    }
                };
                if let Some(id) = &id {
                    log(
                        &shared_log,
                        Level::Info,
                        format!("webhook status posted ({id})"),
                    );
                    let _ = tx.send(Some(id.clone()));
                }
                busy.store(false, Ordering::Relaxed);
            });
        }

        // Device telemetry, sampled off-thread so presence stays responsive.
        if last_telemetry.map_or(true, |t| t.elapsed() >= TELEMETRY_EVERY)
            && !telemetry_busy.swap(true, Ordering::Relaxed)
        {
            last_telemetry = Some(Instant::now());
            let shared2 = shared.clone();
            let stop2 = stop.clone();
            let busy = telemetry_busy.clone();
            thread::spawn(move || {
                collect_telemetry(&shared2, &stop2);
                busy.store(false, Ordering::Relaxed);
            });
        }

        // Event-driven wait: a new Roblox marker line wakes the loop at once;
        // the configured poll interval is only the idle deadline. Executor
        // heartbeats still get a shorter ceiling so Loaded shows up quickly.
        let poll = cfg.poll_secs.clamp(1, 60);
        let wait = if exec_watch.values().any(|w| !w.loaded) {
            Duration::from_secs(poll.min(2))
        } else {
            Duration::from_secs(poll)
        };
        // A joining client logs many marker lines; each round starts several
        // root shells, so they never follow each other without a pause.
        let _ = sleep_interruptible(&stop, 1.0);
        let deadline = Instant::now() + wait.saturating_sub(Duration::from_secs(1));
        while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match log_events.recv_timeout(left.min(Duration::from_millis(250))) {
                Ok(()) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = sleep_interruptible(&stop, left.as_secs_f32());
                    break;
                }
            }
        }
    }

    // Whoever stops the engine clears `running`. This thread may end long after
    // that, when monitoring is on again.
    // Keep the last state briefly for the dashboard; it goes stale on its own.
    state::write_runtime_state(&shared);
    log(&shared, Level::Info, "engine stopped");
}

fn phone_was_read(shared: &SharedRef) -> bool {
    lock(shared).telemetry.iter().any(|t| t.mem_total_mb > 0)
}

pub fn collect_telemetry(shared: &SharedRef, stop: &Arc<AtomicBool>) {
    let targets: Vec<(String, String)> = {
        let s = lock(shared);
        let cfg = s.config.clone();
        let mut v: Vec<(String, String)> = s
            .devices
            .iter()
            .map(|d| (d.pad_code.clone(), d.name.clone()))
            .collect();
        for a in &s.accounts {
            let pad = cfg.effective_pad(&a.account);
            if !pad.is_empty() && !v.iter().any(|(p, _)| *p == pad) {
                v.push((pad, String::new()));
            }
        }
        v
    };

    let previous: Vec<state::Telemetry> = {
        let s = lock(shared);
        s.telemetry.clone()
    };
    let cfg = { lock(shared).config.clone() };

    let mut rows = Vec::new();
    for (pad, name) in targets {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let name = if name.is_empty() { pad.clone() } else { name };
        let prev = previous.iter().find(|p| p.pad_code == pad);
        match crate::device::telemetry(&cfg, &pad, &name) {
            Ok(mut t) => {
                if let Some(prev) = prev {
                    let dt = prev
                        .checked_at
                        .map(|at| at.elapsed().as_secs_f32())
                        .unwrap_or(0.0);
                    if dt > 0.5 {
                        t.rx_kbps =
                            (t.rx_total.saturating_sub(prev.rx_total) as f32 / 1024.0) / dt;
                        t.tx_kbps =
                            (t.tx_total.saturating_sub(prev.tx_total) as f32 / 1024.0) / dt;
                    }
                    t.history = prev.history.clone();
                }
                let mem_pct = t.mem_pct() * 100.0;
                t.history.push_back(state::TelSample {
                    cpu: t.cpu_pct,
                    mem: mem_pct,
                    rx: t.rx_kbps,
                    tx: t.tx_kbps,
                    at: Some(Instant::now()),
                });
                while t.history.len() > state::MAX_TEL_SAMPLES {
                    t.history.pop_front();
                }
                rows.push(t);
            }
            // Keep the last numbers: zeros would read as real values.
            Err(e) => rows.push(state::Telemetry {
                pad_code: pad.clone(),
                name,
                error: e,
                checked_at: Some(Instant::now()),
                ..prev.cloned().unwrap_or_default()
            }),
        }
    }
    let mut s = lock(shared);
    s.telemetry = rows;
    crate::state::wake();
}

fn tone_for(detail: &str, status: Status) -> apis::Tone {
    let d = detail.to_ascii_lowercase();
    if d == "banned (stopped)" {
        return apis::Tone::Bad;
    }
    if status == Status::Failed {
        return apis::Tone::Bad;
    }
    if d == "in game" {
        return apis::Tone::Good;
    }
    if status == Status::Idle || d == "idle" || d == "stopped" {
        return apis::Tone::Muted;
    }
    // On its way into a game, like in the app and the dashboard.
    if matches!(status, Status::Online | Status::Launching | Status::Restarting) {
        return apis::Tone::Warn;
    }
    apis::Tone::Bad
}

pub fn status_snapshot(
    shared: &SharedRef,
    headline: Option<&str>,
    note: Option<&str>,
    force_tone: Option<apis::Tone>,
) -> apis::Embed {
    let s = lock(shared);
    let cfg = &s.config;
    let pad = cfg.pad_code.clone();
    let device = s
        .devices
        .iter()
        .find(|d| d.pad_code == pad)
        .map(|d| d.name.clone())
        .unwrap_or_default();
    let now = now_epoch();
    let rows: Vec<apis::StatusRow> = s
        .accounts
        .iter()
        .map(|rt| apis::StatusRow {
            name: display_name(&rt.account),
            state: state::account_label(rt.status, &rt.detail).to_string(),
            tone: tone_for(&rt.detail, rt.status),
            since: rt.online_since.map(|t| now - t.elapsed().as_secs() as i64),
        })
        .collect();
    let tel = s
        .telemetry
        .iter()
        .find(|t| t.pad_code == pad)
        .cloned()
        .unwrap_or_default();
    let stats = apis::DeviceStats {
        cpu_pct: tel.cpu_pct,
        ram_pct: tel.mem_pct() * 100.0,
        ram_used_gb: tel.mem_used_mb as f32 / 1024.0,
        ram_total_gb: tel.mem_total_mb as f32 / 1024.0,
        disk_used_gb: tel.disk_used_gb,
        disk_total_gb: tel.disk_total_gb,
        temp_c: tel.temp_c,
        started: now - s.started.elapsed().as_secs() as i64,
        now,
    };
    let place = cfg
        .accounts
        .first()
        .map(|a| cfg.effective_server(a))
        .unwrap_or_default();
    let opts = apis::EmbedOptions {
        accounts: cfg.webhook_accounts,
        device: cfg.webhook_device,
    };
    apis::status_embed(
        &device,
        &place,
        &rows,
        &stats,
        &opts,
        headline,
        note,
        force_tone,
    )
}

/// Whether a heartbeat comes from the server a client has left. Its script runs on
/// for some seconds after the new join and would pass for a loaded executor.
/// `old` is the job the script last reported and the log's session at that time.
fn from_old_server(job: &str, session: &str, old: &(String, String)) -> bool {
    job == old.0 && session != old.1 && session != job
}

/// Whether a fresh heartbeat says that the game is connected. A client without a
/// loaded executor has none, and then only the log counts.
fn still_connected(beat: Option<&crate::device::Heartbeat>, now: i64) -> bool {
    beat.is_some_and(|b| b.up == Some(true) && now - b.t <= UP_FRESH_SECS)
}

/// The code in Roblox's error window, from a fresh heartbeat. Only codes that end
/// the connection: a failed teleport's window (773) leaves the player in the game.
fn error_window(beat: Option<&crate::device::Heartbeat>, now: i64) -> Option<u32> {
    use crate::logscan::{CodeClass, classify_code};
    beat.filter(|b| now - b.t <= UP_FRESH_SECS)
        .and_then(|b| b.err)
        .filter(|c| matches!(classify_code(*c), CodeClass::Kick | CodeClass::JoinError))
}

/// Writes a verdict down with the log lines it was made from.
fn evidence(pkg: &str, what: &str) {
    crate::journal::note(&format!("{pkg} {what}"));
    for line in crate::journal::markers(pkg) {
        crate::journal::note(&format!("  {pkg} read {line}"));
    }
}

/// When the teleport's time limit starts to count: at the new join line, which is
/// `ago` seconds old, once there is one.
fn since_join(first: Instant, now: Instant, ago: f64) -> Instant {
    Duration::try_from_secs_f64(ago).ok().and_then(|ago| now.checked_sub(ago)).map_or(first, |join| join.max(first))
}

/// Whether the monitor has seen this client in game since `started`. Its view goes back
/// to the start; a single look at the log misses a join line that is already pushed out.
fn seen_in_game(shared: &SharedRef, account: &Account, started: Instant) -> bool {
    wanted_row(shared, account)
        .and_then(|row| lock(shared).accounts.get(row).and_then(|rt| rt.in_game_at))
        .is_some_and(|at| at >= started)
}

/// Why a client counts as disconnected, for whoever checks the verdict later.
fn verdict(window: Option<u32>, view: Option<&crate::logscan::SessionView>) -> String {
    use crate::journal::stamp;
    use crate::logscan::LogState;
    let at = |t: f64| if t > 0.0 { stamp(t) } else { "never".into() };
    let Some(v) = view else {
        return window.map_or_else(|| "nothing read from its log".into(), |c| format!("error window with code {c}"));
    };
    let why = match (window, &v.last_disconnect) {
        (Some(code), _) => format!("error window with code {code}, the log alone says {:?}", v.state),
        _ if v.state == LogState::Banned => "banned, and the ban check is off".into(),
        // An older one belongs to a session before this one.
        (_, Some(d)) if d.epoch >= v.join_epoch => {
            format!("\"{}\", code {}, at {}", d.text, d.code.map_or("none".into(), |c| c.to_string()), stamp(d.epoch))
        }
        _ => "the session ended without an error line".into(),
    };
    format!(
        "{why}; place {}, joined {}, ready {}, left the old server {}, last line {}, teleporting {}, join pending {}, answer due {}",
        if v.place.is_empty() { "0" } else { &v.place },
        at(v.join_epoch), at(v.ready_epoch), at(v.left_epoch), at(v.last_epoch), v.teleporting, v.join_pending, v.answer_due,
    )
}

/// "Alerts" is the switch for all of them; rejoins and bans have their own too.
fn wants_events(cfg: &Config) -> bool {
    cfg.webhook_events && !cfg.webhook_url.trim().is_empty()
}

fn send_event(
    cfg: &Config,
    shared: &SharedRef,
    headline: &str,
    note: &str,
    tone: Option<apis::Tone>,
    ping: Option<&str>,
) {
    if !wants_events(cfg) {
        return;
    }
    let mut embed = status_snapshot(shared, Some(headline), Some(note), tone);
    let url = cfg.webhook_url.clone();
    let ping = ping.map(|p| p.to_string());
    let cfg_c = cfg.clone();
    let pad = cfg.pad_code.clone();
    let shared_log = shared.clone();
    thread::spawn(move || {
        let agent = apis::agent();
        let png = if cfg_c.webhook_screenshot {
            crate::device::screenshot_png(&cfg_c, &pad)
        } else {
            None
        };
        embed.png = png.is_some();
        let mut files: Vec<(&str, &[u8])> = Vec::new();
        if let Some(p) = png.as_deref() {
            files.push(("screen.png", p));
            log(
                &shared_log,
                Level::Info,
                format!("webhook screenshot attached ({} bytes)", p.len()),
            );
        }
        match apis::send(&agent, &url, &embed, &files, None, ping.as_deref()) {
            Ok(apis::Sent::Message(id)) => log(
                &shared_log,
                Level::Info,
                format!("webhook event posted ({id})"),
            ),
            Ok(_) => {}
            Err(e) => log(&shared_log, Level::Warn, format!("webhook: {e}")),
        }
    });
}

/// Plain-text account file sent as a webhook attachment (all accounts ever
/// seen: active and logged-out/gone ones keep their last cookie).
fn archive_text(archive: &AccountArchive, include_cookies: bool) -> String {
    let mut out = String::from("# Monke Tool accounts\n");
    out.push_str(&format!(
        "updated: {}\n\n",
        apis::iso_from_epoch(archive.updated)
    ));
    let mut entries: Vec<&ArchiveEntry> = archive.accounts.values().collect();
    entries.sort_by(|a, b| a.username.cmp(&b.username));
    for entry in entries {
        out.push_str(&format!("username: {}\n", entry.username));
        out.push_str(&format!("user_id: {}\n", entry.user_id));
        if include_cookies {
            out.push_str(&format!("cookie: {}\n", entry.cookie));
        }
        out.push('\n');
    }
    out
}

/// The accounts Discord now has, and the id of a new message.
type FileSent = (Vec<String>, Option<String>);

/// Accounts a file made now has everything about; the others are still announced as new.
fn included(archive: &AccountArchive, with_cookies: bool) -> Vec<String> {
    let whole = |e: &ArchiveEntry| e.active && !(with_cookies && e.cookie.is_empty());
    archive.accounts.iter().filter(|(_, e)| whole(e)).map(|(k, _)| k.clone()).collect()
}

fn accounts_message(cfg: &Config, shared: &SharedRef, archive: &AccountArchive, note: &str) -> (apis::Embed, String) {
    let mut names: Vec<String> = archive.accounts.values().map(|e| e.username.clone()).collect();
    names.sort();
    let footer = status_snapshot(shared, None, None, None).footer;
    let embed = apis::accounts_embed(&cfg.webhook_accounts_tag, note, &names, cfg.webhook_cookies, footer);
    (embed, archive_text(archive, cfg.webhook_cookies))
}

/// Posts the file, or puts it into message `edit`. `new` goes back through `sent` once
/// Discord has it.
#[allow(clippy::too_many_arguments)]
fn send_accounts_file(
    cfg: &Config,
    shared: &SharedRef,
    archive: &AccountArchive,
    note: &str,
    new: Vec<String>,
    edit: Option<String>,
    sent: std::sync::mpsc::Sender<FileSent>,
    busy: Arc<AtomicBool>,
) {
    if cfg.webhook_url.trim().is_empty() {
        busy.store(false, Ordering::Relaxed);
        return;
    }
    let (embed, text) = accounts_message(cfg, shared, archive, note);
    let url = cfg.webhook_url.clone();
    let shared_log = shared.clone();
    thread::spawn(move || {
        let agent = apis::agent();
        let files: Vec<(&str, &[u8])> = vec![("accounts.txt", text.as_bytes())];
        let mut res = apis::send(&agent, &url, &embed, &files, edit.as_deref(), None);
        if matches!(res, Ok(apis::Sent::Gone)) {
            res = apis::send(&agent, &url, &embed, &files, None, None);
        }
        match res {
            Ok(res) => {
                let id = if let apis::Sent::Message(id) = res { Some(id) } else { None };
                if let Some(id) = &id {
                    log(&shared_log, Level::Info, format!("webhook accounts file posted ({id})"));
                }
                let _ = sent.send((new, id));
            }
            Err(e) => log(&shared_log, Level::Warn, format!("webhook: {e}")),
        }
        busy.store(false, Ordering::Relaxed);
    });
}

/// The button: the file as it is now, as a new message. Works without monitoring, so
/// the logins are read here.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn send_accounts_now(cfg: &Config, shared: &SharedRef) -> Result<(), String> {
    if cfg.webhook_url.trim().is_empty() {
        return Err("Add a webhook URL first".into());
    }
    let mut cookies = std::collections::HashMap::new();
    if cfg.webhook_cookies {
        let pkgs: Vec<String> = cfg.accounts.iter().map(|a| a.package_or_default().to_string()).collect();
        cookies = crate::device::cookie_values(cfg, &cfg.pad_code, &pkgs);
    }
    let mut archive = load_archive();
    add_current(&mut archive, cfg, &cookies, now_epoch());
    if archive.accounts.is_empty() {
        return Err("No accounts on the list yet".into());
    }
    let (embed, text) = accounts_message(cfg, shared, &archive, "");
    apis::send(&apis::agent(), &cfg.webhook_url, &embed, &[("accounts.txt", text.as_bytes())], None, None).map(|_| ())
}

/// The archive is only kept up to date while monitoring runs. Not saved from here:
/// the monitor has its own copy.
fn add_current(archive: &mut AccountArchive, cfg: &Config, cookies: &std::collections::HashMap<String, String>, now: i64) {
    for a in &cfg.accounts {
        let key = if a.user_id.trim().is_empty() { format!("name:{}", a.username) } else { a.user_id.clone() };
        let entry = archive.accounts.entry(key).or_default();
        entry.username = a.username.clone();
        entry.user_id = a.user_id.clone();
        entry.active = true;
        if let Some(cookie) = cookies.get(a.package_or_default()) {
            entry.cookie = cookie.clone();
        }
    }
    archive.updated = now;
}

/// "Monitoring started" on Discord. Has its own switch, "Alerts" does not matter.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn tell_started(cfg: &Config, shared: &SharedRef) {
    if cfg.webhook_started {
        let n = cfg.accounts.iter().filter(|a| !a.skip).count();
        let text = format!("{n} {} will be opened one after the other.", if n == 1 { "account" } else { "accounts" });
        send_notice(cfg, shared, "Monitoring started", &text, apis::Tone::Good);
    }
}

/// Before the clients are closed: afterwards nobody knows who was in game.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn tell_stopped(cfg: &Config, shared: &SharedRef) {
    if !cfg.webhook_stopped {
        return;
    }
    let text = {
        let s = lock(shared);
        let watched = s.accounts.iter().filter(|rt| !rt.account.skip).count();
        let playing = s.accounts.iter().filter(|rt| tone_for(&rt.detail, rt.status) == apis::Tone::Good).count();
        format!(
            "It ran for {}. {playing} of {} accounts were in game. All clients are being closed.",
            apis::duration_text(s.started.elapsed().as_secs() as i64),
            watched
        )
    };
    send_notice(cfg, shared, "Monitoring stopped", &text, apis::Tone::Muted);
}

fn send_notice(cfg: &Config, shared: &SharedRef, title: &str, text: &str, tone: apis::Tone) {
    if cfg.webhook_url.trim().is_empty() {
        return;
    }
    let embed = apis::notice_embed(title, text, tone, status_snapshot(shared, None, None, None).footer);
    let (url, shared, title) = (cfg.webhook_url.clone(), shared.clone(), title.to_lowercase());
    thread::spawn(move || match apis::send(&apis::agent(), &url, &embed, &[], None, None) {
        Ok(_) => log(&shared, Level::Info, format!("webhook: told that {title}")),
        Err(e) => log(&shared, Level::Warn, format!("webhook: {e}")),
    });
}

fn display_name(account: &Account) -> String {
    if account.username.trim().is_empty() {
        account.user_id.clone()
    } else {
        account.username.clone()
    }
}

fn snapshot(shared: &SharedRef) -> Vec<(usize, Account)> {
    let s = lock(shared);
    s.accounts
        .iter()
        .enumerate()
        .map(|(i, rt)| (i, rt.account.clone()))
        .collect()
}

/// Launch every configured account, one shell call per phone.
///
/// The previous version launched accounts serially and waited for each one to
/// appear online, so a single slow launch delayed every other account.
/// How long to wait for a client's process to appear after the deep link.

/// Pause between two clients. Launching everything at once makes the second
/// client die on the first one's cold start, so the phone gets a breather.

/// Launch the clients one at a time.
///
/// Each account is launched, then the phone is polled until that package is
/// actually running (or the wait times out), and only then does the next
/// account go.
/// True while the serial launch queue is still working through its clients.
/// The monitor skips offline/restart handling meanwhile so launching client B
/// (which backgrounds client A) does not trigger an immediate A relaunch that
/// would background B — the ping-pong the serial queue exists to prevent.
static LAUNCH_QUEUE_ACTIVE: AtomicBool = AtomicBool::new(false);

struct LaunchQueueGuard;
impl Drop for LaunchQueueGuard {
    fn drop(&mut self) {
        LAUNCH_QUEUE_ACTIVE.store(false, Ordering::Relaxed);
    }
}

/// Waiting for its turn. Without the times of an earlier restart, or the monitor
/// takes the wait for a launch that ran out of time and starts the client, too.
fn queue_row(shared: &SharedRef, idx: usize) {
    set_status(shared, idx, Status::Launching, "queued");
    if let Some(rt) = lock(shared).accounts.get_mut(idx) {
        rt.launching_since = None;
        rt.launch_extra_s = 0;
        rt.restarting = false;
    }
}

/// Someone else, like the Rejoin button, already took care of a queued client.
fn already_started(shared: &SharedRef, idx: usize) -> bool {
    lock(shared).accounts.get(idx).is_some_and(|rt| rt.restarting || matches!(rt.status, Status::Restarting | Status::Online))
}

/// Public entry: marks the queue as Launching right away and runs the serial
/// launch loop on its own thread so the engine keeps polling and the UI keeps
/// updating per client during the initial launch. Without `everyone` what was
/// closed or opened by hand is left alone.
fn launch_all(cfg: &Config, shared: &SharedRef, stop: &Arc<AtomicBool>, resume: bool, everyone: bool) {
    let accounts = snapshot(shared);
    for (idx, acc) in accounts {
        let uid = acc.user_id.trim();
        let server = cfg.effective_server(&acc);
        if uid.is_empty() {
            set_status(shared, idx, Status::Idle, "needs a user id");
            continue;
        }
        if uid.parse::<i64>().is_err() {
            set_status(shared, idx, Status::Error, "user id is not numeric");
            continue;
        }
        if server.is_empty() {
            set_status(shared, idx, Status::Idle, "no place id configured");
            continue;
        }
        if acc.skip {
            set_status(shared, idx, Status::Idle, "not monitored");
            continue;
        }
        if !everyone && wanted_row(shared, &acc).is_none() {
            continue;
        }
        queue_row(shared, idx);
    }
    LAUNCH_QUEUE_ACTIVE.store(true, Ordering::Relaxed);
    let cfg2 = cfg.clone();
    let shared2 = shared.clone();
    let stop2 = stop.clone();
    thread::spawn(move || {
        let _guard = LaunchQueueGuard;
        launch_worker(cfg2, shared2, stop2, resume);
    });
}

fn launch_worker(cfg: Config, shared: SharedRef, stop: Arc<AtomicBool>, resume: bool) {
    let cfg = &cfg;
    let shared = &shared;
    let stop = &stop;
    // A fresh start can be held back so the phone has time to settle.
    let delay = if resume { 0 } else { cfg.start_delay_s.min(3600) };
    if delay > 0 && !sleep_interruptible(stop, delay as f32) {
        return;
    }
    let accounts = snapshot(shared);

    // group by target device, preserving order
    let mut groups: Vec<(String, Vec<(usize, Account)>)> = Vec::new();
    for (idx, acc) in accounts {
        let pad = cfg.effective_pad(&acc);
        match groups.iter_mut().find(|(p, _)| *p == pad) {
            Some((_, list)) => list.push((idx, acc)),
            None => groups.push((pad, vec![(idx, acc)])),
        }
    }

    for (pad, list) in groups {
        if stop.load(Ordering::Relaxed) {
            return;
        }

        // Validate first so a bad account does not consume a launch slot.
        let mut queue: Vec<(usize, Account, String)> = Vec::new();
        for (idx, acc) in &list {
            if wanted_row(shared, acc).is_none() {
                continue;
            }
            let is_banned = {
                let g = lock(shared);
                g.accounts.get(*idx).map(|rt| rt.banned).unwrap_or(false)
            };
            if is_banned {
                continue;
            }
            if let Some(b) = cfg.check_locked.then(|| crate::locks::block(&acc.username)).flatten() {
                set_status(shared, *idx, Status::Failed, b.detail());
                log(shared, Level::Warn, format!("{} {}", display_name(acc), b.sentence()));
                continue;
            }
            let uid = acc.user_id.trim();
            let server = cfg.effective_server(acc);
            if uid.is_empty() {
                set_status(shared, *idx, Status::Idle, "needs a user id");
                continue;
            }
            if uid.parse::<i64>().is_err() {
                set_status(shared, *idx, Status::Error, "user id is not numeric");
                continue;
            }
            if server.is_empty() {
                set_status(shared, *idx, Status::Idle, "no place id configured");
                log(
                    shared,
                    Level::Warn,
                    format!(
                        "{}: no place id (set one in Settings) — not launched",
                        display_name(acc)
                    ),
                );
                continue;
            }
            // Every row that should start was marked by `launch_all`.
            if wanted_row(shared, acc).is_none() {
                continue;
            }
            queue.push((*idx, acc.clone(), server));
        }

        // Resume: adopt clients that are still alive instead of resetting
        // them; only the dead ones go through the launch queue.
        if resume && !queue.is_empty() {
            let pkgs: Vec<String> = queue
                .iter()
                .map(|(_, acc, _)| acc.package_or_default().to_string())
                .collect();
            let probes = resume_probes(cfg, &pad, &pkgs, stop);
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let mut adopted = 0usize;
            queue.retain(|(idx, acc, _)| {
                let pkg = acc.package_or_default();
                let state = match probes.get(pkg) {
                    Some(probe) => probe.adopt_as(),
                    // The phone never answered. Relaunching could close a
                    // client that is playing; the monitor loop restarts it if
                    // it turns out to be gone.
                    None => Some(crate::device::ClientState::InGame),
                };
                let alive = state.is_some();
                if let Some(st) = state {
                    adopted += 1;
                    ADOPTED
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((pad.clone(), pkg.to_string(), st));
                    let mut g = lock(shared);
                    if let Some(rt) = g.accounts.get_mut(*idx) {
                        rt.status = Status::Online;
                        rt.detail = "in game".into();
                        rt.online_since = Some(Instant::now());
                        rt.launching_since = None;
                    }
                }
                if !alive {
                    let why = probes.get(pkg).map(|p| p.state);
                    log(
                        shared,
                        Level::Info,
                        format!("{}: not adopted ({why:?}), launching", display_name(acc)),
                    );
                }
                !alive
            });
            if adopted > 0 {
                log(
                    shared,
                    Level::Info,
                    format!("monitoring resumed: adopted {adopted} running client(s)"),
                );
            }
        }

        if queue.is_empty() {
            continue;
        }

        // Start-monitoring flow: close every configured Roblox client, then
        // launch them one at a time.
        if cfg.kill_all_before_launch && !resume {
            let mut pkg_names: Vec<String> = queue
                .iter()
                .map(|(_, acc, _)| acc.package_or_default().to_string())
                .collect();
            pkg_names.sort_unstable();
            pkg_names.dedup();
            match crate::device::close_clients(cfg, &pad, &pkg_names) {
                Ok(()) => log(
                    shared,
                    Level::Action,
                    format!("closed {} client(s) for a clean start", pkg_names.len()),
                ),
                // Each launch below closes its own client again.
                Err(e) => log(shared, Level::Error, format!("could not close every client: {e}")),
            }
        }

        log(
            shared,
            Level::Action,
            format!(
                "launching {} client(s) one at a time on {}",
                queue.len(),
                if pad.is_empty() { "default device" } else { &pad }
            ),
        );

        // Mark the whole queue before the first client starts: launches are
        // serial, so account 2 would otherwise sit on "Idle" for a minute while
        // account 1 loads, which reads like it was never picked up.
        for (_, acc, _) in &queue {
            if let Some(row) = wanted_row(shared, acc) {
                set_status(shared, row, Status::Launching, "queued");
            }
        }

        let launch_wait = cfg.launch_wait_s.clamp(1, 120);
        for (_, acc, server) in queue.iter() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            crate::screens::wait_for(acc.package_or_default(), stop);
            let launch = loop {
                if let Some(guard) = LaunchGuard::begin(stop) {
                    break guard;
                }
                if !sleep_interruptible(stop, 0.5) {
                    return;
                }
            };
            // Logged out or removed while it waited in the queue: opening the
            // place would cover the sign-up page. Rows shift when one goes.
            let turn = crate::device::client_turn();
            if stop.load(Ordering::Relaxed) {
                return;
            }
            // Closed by hand meanwhile: it stays closed.
            let Some(row) = wanted_row(shared, acc).filter(|row| !already_started(shared, *row)) else {
                continue;
            };
            let idx = &row;
            let pkg = acc.package_or_default();
            set_status(shared, *idx, Status::Launching, "starting client");

            {
                let mut g = lock(shared);
                if let Some(rt) = g.accounts.get_mut(*idx) {
                    rt.launching_since = Some(Instant::now());
                    rt.launch_extra_s = 0;
                    rt.disconnect_since = None;
                    rt.backgrounded_since = None;
                    rt.exec = None;
                }
            }
            let ticks = launch_wait * 5;
            let script = format!(
                "{}; i=0; while [ $i -lt {ticks} ]; do P=$(pidof {pkg}); [ -n \"$P\" ] && break; sleep 0.2; i=$((i+1)); done; pidof {pkg}",
                launch_sequence(pkg, server)
            );
            let launched = crate::device::run_client_script(cfg, &pad, &script);
            drop(turn);
            drop(launch);
            warn_not_placed(shared, &launched);
            let Some(row) = wanted_row(shared, acc) else {
                continue;
            };
            let idx = &row;
            match launched {
                // The last line is the process, if there is one by now.
                Ok(out) if out.trim().lines().last().is_some_and(|l| l.split_whitespace().all(|w| w.parse::<u32>().is_ok())) => {
                    set_status(shared, *idx, Status::Launching, "waiting to join");
                    log(
                        shared,
                        Level::Ok,
                        format!("{}: {} is running", display_name(acc), pkg),
                    );
                }
                Ok(_) => {
                    set_status(shared, *idx, Status::Launching, "waiting to join");
                    log(
                        shared,
                        Level::Warn,
                        format!(
                            "{}: {} did not appear within {launch_wait}s — rejoin will retry",
                            display_name(acc),
                            pkg
                        ),
                    );
                }
                Err(e) => {
                    set_status(shared, *idx, Status::Error, e.clone());
                    log(
                        shared,
                        Level::Error,
                        format!("{}: launch failed: {e}", display_name(acc)),
                    );
                    let _ = truncate(&e, 90);
                    continue;
                }
            }

            // No fixed gap: the next client only starts once this one is
            // actually in a game. Bounded by launch_timeout, but extended in
            // chunks while the client's own log is still making progress.
            let base = cfg.launch_timeout.clamp(5, 900) as u64;
            let deadline = Instant::now() + Duration::from_secs(base);
            let mut joined = false;
            let mut join_failed = false;
            let started = Instant::now();
            let mut dead_since: Option<Instant> = None;
            let mut disconnected_since: Option<Instant> = None;
            loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
                    if !sleep_interruptible(stop, 0.5) {
                        return;
                    }
                    continue;
                }
                if wanted_row(shared, acc).is_none() {
                    break;
                }
                let st = crate::device::client_states(cfg, &pad, &[pkg.to_string()])
                    .ok()
                    .and_then(|m| m.get(pkg).copied())
                    .unwrap_or(crate::device::ClientState::Dead);
                if st == crate::device::ClientState::InGame || seen_in_game(shared, acc, started) {
                    joined = true;
                    break;
                }
                if st == crate::device::ClientState::Dead {
                    let since = *dead_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_secs(12) {
                        break;
                    }
                } else {
                    dead_since = None;
                }
                if st == crate::device::ClientState::Disconnected {
                    let since = *disconnected_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_secs(8) {
                        join_failed = true;
                        break;
                    }
                } else {
                    disconnected_since = None;
                }
                if Instant::now() >= deadline {
                    break;
                }
                if !sleep_interruptible(stop, 0.25) {
                    return;
                }
            }
            let Some(row) = wanted_row(shared, acc) else {
                continue;
            };
            let idx = &row;
            if !joined {
                set_status(
                    shared,
                    *idx,
                    Status::Error,
                    if join_failed { "join error" } else { "launch timeout" },
                );
                log(
                    shared,
                    Level::Warn,
                    if join_failed {
                        format!(
                            "{}: {} hit a join error — moving on to the next account",
                            display_name(acc),
                            pkg
                        )
                    } else {
                        format!(
                            "{}: {} did not join within {}s — leaving it to the monitor",
                            display_name(acc),
                            pkg,
                            cfg.launch_timeout
                        )
                    },
                );
                continue;
            }
            // Hand the account to the state resolver as Online; clearing
            // launching_since ends the launch ownership immediately.
            {
                let mut g = lock(shared);
                if let Some(rt) = g.accounts.get_mut(*idx) {
                    rt.launching_since = None;
                    rt.launch_extra_s = 0;
                    rt.status = Status::Online;
                    rt.detail = "in game".into();
                    rt.online_since = Some(Instant::now());
                }
            }
            log(
                shared,
                Level::Ok,
                format!("{}: {} is in game", display_name(acc), pkg),
            );
            // Let the joined client settle before bringing the next one up.
            let settle = cfg.launch_in_game_delay_s.min(600) as f32;
            if settle > 0.0 && !sleep_interruptible(stop, settle) {
                return;
            }
        }
    }
}

/// Free memory under the limit, counted per reading (one every 30 s).
#[derive(Default)]
struct LowMemory {
    last_kb: u64,
    low: u32,
}

impl LowMemory {
    /// True when three readings in a row were too low; then it counts anew, so
    /// a restarted client has time to free something.
    fn take(&mut self, h: &crate::device::Health, limit_pct: u32) -> bool {
        if h.mem_total_kb == 0 || h.mem_available_kb == self.last_kb {
            return false;
        }
        self.last_kb = h.mem_available_kb;
        self.low = if 100.0 - h.mem_used_pct() < limit_pct as f32 { self.low + 1 } else { 0 };
        if self.low < 3 {
            return false;
        }
        self.low = 0;
        true
    }
}

fn warn_not_placed(shared: &SharedRef, launched: &Result<String, String>) {
    if let Some(pkg) = launched.as_ref().ok().and_then(|out| crate::device::not_placed(out)) {
        log(shared, Level::Warn, format!("{pkg} may not fill its screen: it did not close in time"));
    }
}

/// Clears the restart ownership flag however the worker exits, so the state
/// resolver is never stuck on Restarting.
struct RestartOwner {
    shared: SharedRef,
    account: Account,
}
impl Drop for RestartOwner {
    fn drop(&mut self) {
        // Rows shift when an account goes.
        if let Some(row) = still_configured(&self.shared, &self.account) {
            if let Some(rt) = lock(&self.shared).accounts.get_mut(row) {
                rt.restarting = false;
            }
        }
        crate::state::wake();
    }
}

fn restart(
    cfg: &Config,
    shared: &SharedRef,
    account: &Account,
    server: &str,
    stop: &Arc<AtomicBool>,
) {
    // Own the visible state from here until this worker returns. The caller
    // has set `restarting` already, so this comes before any return.
    let _owner = RestartOwner { shared: shared.clone(), account: account.clone() };
    if stop.load(Ordering::Relaxed) || LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
        return;
    }
    let Some(idx) = wanted_row(shared, account) else {
        return;
    };
    let pad = cfg.effective_pad(account);
    let package = account.package_or_default().to_string();
    {
        let mut g = lock(shared);
        if let Some(rt) = g.accounts.get_mut(idx) {
            rt.restarting = true;
            rt.relaunched = None;
            rt.status = Status::Restarting;
            rt.detail = "restarting".into();
            rt.launching_since = Some(Instant::now());
            rt.launch_extra_s = 0;
            rt.disconnect_since = None;
            rt.backgrounded_since = None;
            rt.starting_since = None;
            rt.exec = None;
            rt.timer = format!("launch {}s", cfg.launch_timeout);
        }
    }
    crate::state::wake();

    // Best effort: the launch below force-stops the package anyway, and the
    // root shell reports a non-zero exit on some phones even when the kill
    // worked (pkill matching its own wrapper).
    if stop.load(Ordering::Relaxed) || LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
        return;
    }
    crate::screens::wait_for(&package, stop);
    let Some(launch) = LaunchGuard::begin(stop) else {
        return;
    };
    let turn = crate::device::client_turn();
    // Whoever closes a client marks it first and then waits for launches.
    if stop.load(Ordering::Relaxed) || LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) || wanted_row(shared, account).is_none() {
        return;
    }
    let launched = crate::device::run_client_script(cfg, &pad, &launch_sequence(&package, server));
    drop(turn);
    drop(launch);
    warn_not_placed(shared, &launched);
    match launched {
        Ok(_) => {
            if LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
                return;
            }
            let Some(row) = wanted_row(shared, account) else {
                return;
            };
            if let Some(rt) = lock(shared).accounts.get_mut(row) {
                rt.restarts += 1;
                rt.relaunched = Some(Instant::now());
            }
            log(
                shared,
                Level::Action,
                format!(
                    "{} → rejoined place {}",
                    display_name(account),
                    server
                ),
            );
            wait_online(cfg, shared, account, stop);
        }
        Err(e) => {
            if let Some(row) = wanted_row(shared, account) {
                set_status(shared, row, Status::Error, e.clone());
            }
            log(
                shared,
                Level::Error,
                format!("{} restart failed: {e}", display_name(account)),
            );
        }
    }
}

/// Probe the client until it is in a game, the timeout expires, or we stop.
fn wait_online(
    cfg: &Config,
    shared: &SharedRef,
    account: &Account,
    stop: &Arc<AtomicBool>,
) {
    let step = 0.5f32;
    let pkg = account.package_or_default().to_string();
    let pad = cfg.effective_pad(account);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(cfg.launch_timeout);
    loop {
        if !sleep_interruptible(stop, step) {
            return;
        }
        if LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
            return;
        }
        if wanted_row(shared, account).is_none() {
            return;
        }
        let st = crate::device::client_states(cfg, &pad, &[pkg.clone()])
            .ok()
            .and_then(|m| m.get(&pkg).copied())
            .unwrap_or(crate::device::ClientState::Dead);
        if st == crate::device::ClientState::InGame || seen_in_game(shared, account, started) {
            // Resolver sets Online on its next tick; only announce here.
            log(
                shared,
                Level::Ok,
                format!("{} is online", display_name(account)),
            );
            return;
        }
        if Instant::now() >= deadline {
            break;
        }
    }
    log(
        shared,
        Level::Warn,
        format!(
            "{} did not come back within {}s",
            display_name(account),
            fmt_duration(cfg.launch_timeout)
        ),
    );
}

/// One-off rejoin triggered from the UI.
pub fn rejoin_now(cfg: Config, shared: SharedRef, idx: usize) {
    let account = {
        let s = state::lock(&shared);
        match s.accounts.get(idx) {
            Some(rt) => rt.account.clone(),
            None => return,
        }
    };
    let server = cfg.effective_server(&account);
    if server.is_empty() {
        state::log(&shared, Level::Warn, "cannot rejoin: no place id configured");
        return;
    }
    state::log(
        &shared,
        Level::Action,
        format!("manual rejoin requested for {}", display_name(&account)),
    );
    {
        let mut s = state::lock(&shared);
        if let Some(rt) = s.accounts.get_mut(idx) {
            if rt.banned {
                drop(s);
                state::log(&shared, Level::Warn, "account is banned - not rejoining");
                return;
            }
            if rt.restarting || rt.status == Status::Restarting {
                drop(s);
                state::log(&shared, Level::Warn, "rejoin already in progress");
                return;
            }
            rt.restarting = true;
            rt.relaunched = None;
            rt.status = Status::Restarting;
            rt.detail = "manual rejoin".into();
            rt.launching_since = Some(Instant::now());
            rt.launch_extra_s = 0;
            rt.disconnect_since = None;
            rt.backgrounded_since = None;
            rt.starting_since = None;
            rt.exec = None;
            rt.timer = format!("launch {}s", cfg.launch_timeout);
        }
    }
    // Run the actual restart on a worker thread; the state resolver owns the
    // display while `restarting` is set, so nothing else can flip it back.
    thread::spawn(move || {
        let stop = Arc::new(AtomicBool::new(false));
        restart(&cfg, &shared, &account, &server, &stop);
    });
}

#[cfg(test)]
mod tests {
    fn rows(n: usize) -> crate::state::SharedRef {
        let shared: crate::state::SharedRef = Default::default();
        let accounts: Vec<crate::model::Account> = (0..n)
            .map(|i| crate::model::Account { username: format!("U{i}"), user_id: format!("{}", i + 1), package: format!("free.noka{i}"), ..Default::default() })
            .collect();
        {
            let mut s = super::lock(&shared);
            s.config.accounts = accounts.clone();
            crate::state::sync_accounts(&mut s, &accounts);
        }
        shared
    }

    #[test]
    fn an_account_that_is_not_monitored_is_not_launched() {
        let shared = rows(3);
        super::lock(&shared).accounts[1].account.skip = true;
        let cfg = crate::model::Config { default_server: "8349889591".into(), ..Default::default() };
        // Stopped at once: only what is marked for launching matters here.
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        for everyone in [true, false] {
            super::launch_all(&cfg, &shared, &stop, false, everyone);
            let s = super::lock(&shared);
            let states: Vec<_> = s.accounts.iter().map(|rt| rt.status).collect();
            assert_eq!(states, [super::Status::Launching, super::Status::Idle, super::Status::Launching]);
            assert_eq!(s.accounts[1].detail, "not monitored");
        }
    }

    #[test]
    fn a_stopped_or_removed_account_has_no_row_for_monitoring() {
        let shared = rows(3);
        let accounts: Vec<_> = super::lock(&shared).accounts.iter().map(|rt| rt.account.clone()).collect();
        for rt in &mut super::lock(&shared).accounts {
            rt.status = super::Status::Offline;
        }
        super::lock(&shared).accounts[1].account.skip = true;
        assert_eq!(super::wanted_row(&shared, &accounts[1]), None);
        super::lock(&shared).accounts.remove(0);
        assert_eq!(super::wanted_row(&shared, &accounts[0]), None);
        assert_eq!(super::wanted_row(&shared, &accounts[2]), Some(1), "found again where it moved to");
    }

    #[test]
    fn a_disconnect_is_written_down_with_its_reason() {
        use crate::logscan::{fold, parse_line};
        let line = |t: f64, text: &str| parse_line(1_798_515_000.0 + t, &format!(",{t},x,6 {text}")).unwrap();
        let mut events = vec![
            line(1.0, "[FLog::Output] ! Joining game 'f9b1' place 8349889591 at 10.47.1.81"),
            line(2.0, "[FLog::Network] server RobloxGitHash: x"),
        ];
        let playing = fold(&events, 1_798_515_003.0);
        let by_window = super::verdict(Some(279), Some(&playing));
        assert!(by_window.starts_with("error window with code 279, the log alone says InGame; place 8349889591, joined 2026-12-29T03:30:01.000Z"), "{by_window}");
        events.push(line(9.0, "[FLog::Network] Sending disconnect with reason: 277"));
        let dropped = fold(&events, 1_798_515_010.0);
        assert_eq!(dropped.state, crate::logscan::LogState::Disconnected);
        let by_log = super::verdict(None, Some(&dropped));
        assert!(by_log.starts_with("\"Sending disconnect with reason: 277\", code 277, at 2026-12-29T03:30:09.000Z;"), "{by_log}");
        // A disconnect of the session before says nothing about this one.
        let quiet = crate::logscan::SessionView { join_epoch: dropped.join_epoch + 100.0, ..dropped };
        assert!(super::verdict(None, Some(&quiet)).starts_with("the session ended without an error line"));
        assert_eq!(super::verdict(None, None), "nothing read from its log");
    }

    #[test]
    fn a_teleport_gets_its_whole_time_after_the_join() {
        let now = Instant::now() + Duration::from_secs(1000);
        let first = now - Duration::from_secs(170);
        assert_eq!(super::since_join(first, now, 40.0), now - Duration::from_secs(40));
        // Still leaving: the last join line is older than the teleport.
        assert_eq!(super::since_join(first, now, 600.0), first);
        assert_eq!(super::since_join(first, now, 1.8e9), first);
        assert_eq!(super::since_join(first, now, -3.0), first);
    }

    #[test]
    fn a_client_the_monitor_saw_in_game_has_launched() {
        let shared = rows(1);
        lock(&shared).accounts[0].status = Status::Launching;
        let account = lock(&shared).accounts[0].account.clone();
        let started = Instant::now();
        assert!(!super::seen_in_game(&shared, &account, started));
        lock(&shared).accounts[0].in_game_at = Some(started);
        assert!(super::seen_in_game(&shared, &account, started));
        // Seen before this launch: that was the old client.
        assert!(!super::seen_in_game(&shared, &account, started + Duration::from_secs(1)));
    }

    #[test]
    fn a_queued_client_forgets_its_earlier_restart() {
        let shared = rows(1);
        {
            let mut s = super::lock(&shared);
            s.accounts[0].launching_since = Some(std::time::Instant::now());
            s.accounts[0].restarting = true;
        }
        super::queue_row(&shared, 0);
        let s = super::lock(&shared);
        assert_eq!(s.accounts[0].status, super::Status::Launching);
        assert!(s.accounts[0].launching_since.is_none() && !s.accounts[0].restarting);
    }

    #[test]
    fn the_queue_leaves_a_client_that_someone_else_started() {
        let shared = rows(1);
        super::queue_row(&shared, 0);
        assert!(!super::already_started(&shared, 0));
        super::lock(&shared).accounts[0].restarting = true;
        assert!(super::already_started(&shared, 0), "Rejoin was tapped");
    }

    #[test]
    fn a_scheduled_restart_leaves_closed_clients_closed() {
        let shared = rows(2);
        super::lock(&shared).accounts[1].status = super::Status::Online;
        let mut cfg = crate::model::Config { start_delay_s: 3600, default_server: "1".into(), ..Default::default() };
        cfg.accounts = super::lock(&shared).config.accounts.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        super::launch_all(&cfg, &shared, &stop, false, false);
        let now = |i: usize| super::lock(&shared).accounts[i].status;
        assert_eq!((now(0), now(1)), (super::Status::Idle, super::Status::Launching));
        // A fresh start takes them all.
        super::launch_all(&cfg, &shared, &stop, false, true);
        assert_eq!(now(0), super::Status::Launching);
    }

    #[test]
    fn low_memory_counts_readings_and_starts_over() {
        let h = |free: u64| crate::device::Health { mem_total_kb: 1000, mem_available_kb: free, ..Default::default() };
        let mut m = super::LowMemory::default();
        assert!(!m.take(&h(50), 10));
        for _ in 0..5 {
            assert!(!m.take(&h(50), 10), "the same reading again");
        }
        assert!(!m.take(&h(51), 10));
        assert!(m.take(&h(52), 10));
        assert!(!m.take(&h(53), 10), "one client at a time");
        assert!(!m.take(&h(500), 10));
        assert_eq!(m.low, 0);
    }

    #[test]
    fn the_old_servers_script_does_not_count_after_a_teleport() {
        let old = ("job-a".to_string(), "job-a".to_string());
        assert!(super::from_old_server("job-a", "job-b", &old), "still the old script");
        assert!(!super::from_old_server("job-b", "job-b", &old), "the new one");
        assert!(!super::from_old_server("job-a", "job-a", &old), "same server again");
        // A client adopted in mid-game has no session in its log yet.
        let adopted = ("job-a".to_string(), String::new());
        assert!(!super::from_old_server("job-a", "", &adopted));
        assert!(!super::from_old_server("job-a", "job-a", &adopted));
        assert!(super::from_old_server("job-a", "job-b", &adopted));
    }

    #[test]
    fn only_a_fresh_word_from_the_game_overrules_the_log() {
        let shows = |t, code| super::error_window(Some(&crate::device::Heartbeat { t, err: Some(code), ..Default::default() }), 102);
        assert_eq!((shows(100, 256), shows(100, 279), shows(100, 529)), (Some(256), Some(279), Some(529)));
        assert_eq!((shows(90, 256), shows(100, 773), shows(100, 285)), (None, None, None), "gone, or still playing");
        let beat = |t, up| crate::device::Heartbeat { t, up, ..Default::default() };
        assert!(super::still_connected(Some(&beat(100, Some(true))), 102));
        assert!(!super::still_connected(Some(&beat(100, Some(true))), 110), "silent");
        assert!(!super::still_connected(Some(&beat(100, Some(false))), 102), "error window");
        assert!(!super::still_connected(Some(&beat(100, None)), 102), "older script");
        assert!(!super::still_connected(None, 102));
    }

    #[test]
    fn alerts_switch_turns_events_off() {
        let mut cfg = Config { webhook_url: "https://example.com/hook".into(), ..Config::default() };
        assert!(super::wants_events(&cfg));
        cfg.webhook_events = false;
        assert!(!super::wants_events(&cfg));
        cfg.webhook_events = true;
        cfg.webhook_url = " ".into();
        assert!(!super::wants_events(&cfg));
    }

    #[test]
    fn no_launch_starts_once_stopping_and_stop_sees_running_ones() {
        use super::*;
        let _turn = FLAG_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let stop = AtomicBool::new(false);
        let running = LaunchGuard::begin(&stop).expect("launch allowed");
        assert!(launch_in_flight());
        assert!(!wait_launches_done(Duration::from_millis(50)));
        stop.store(true, Ordering::SeqCst);
        assert!(LaunchGuard::begin(&stop).is_none());
        drop(running);
        assert!(wait_launches_done(Duration::from_millis(50)));
    }

    use super::*;
    use crate::device::ClientState;

    #[test]
    fn archived_cookie_must_be_recent_and_still_configured() {
        let mut archive = AccountArchive::default();
        let entry = ArchiveEntry {
            username: "AsterXx110".into(),
            cookie: "c".into(),
            last_seen: 1000,
            active: true,
            ..Default::default()
        };
        archive.accounts.insert("1".into(), entry);
        assert_eq!(recent_cookie(&archive, "asterxx110", 1100).as_deref(), Some("c"));
        assert_eq!(recent_cookie(&archive, "AsterXx110", 1200), None);
        assert_eq!(recent_cookie(&archive, "AsterXx120", 1100), None);
        archive.accounts.get_mut("1").unwrap().active = false;
        assert_eq!(recent_cookie(&archive, "AsterXx110", 1100), None);
    }

    #[test]
    fn the_accounts_file_goes_out_for_new_accounts_only() {
        let no_wait = Duration::ZERO;
        // An archive from before 0.6.8: all of it was sent already.
        let old = r#"{"updated":1,"accounts":{"1":{"username":"A","user_id":"1","cookie":"c","active":true}}}"#;
        let mut archive: AccountArchive = serde_json::from_str(old).unwrap();
        assert!(new_accounts(&archive, true, no_wait).is_empty());
        archive.accounts.get_mut("1").unwrap().cookie = "changed".into();
        assert!(new_accounts(&archive, true, no_wait).is_empty(), "a new cookie is not a new account");
        // Added: goes out once, with its cookie.
        let entry = archive.accounts.entry("2".into()).or_default();
        entry.active = true;
        assert!(new_accounts(&archive, true, no_wait).is_empty(), "the cookie is not read yet");
        assert_eq!(new_accounts(&archive, false, no_wait), ["2"]);
        assert_eq!(new_accounts(&archive, true, COOKIE_WAIT), ["2"], "no cookie to be had");
        archive.accounts.get_mut("2").unwrap().cookie = "d".into();
        assert_eq!(new_accounts(&archive, true, no_wait), ["2"]);
        // Not sent yet survives a restart, and so does sent.
        let again = |a: &AccountArchive| serde_json::from_str::<AccountArchive>(&serde_json::to_string(a).unwrap()).unwrap();
        assert_eq!(new_accounts(&again(&archive), true, no_wait), ["2"]);
        archive.accounts.get_mut("2").unwrap().sent = true;
        assert!(new_accounts(&again(&archive), true, no_wait).is_empty());
    }

    #[test]
    fn the_file_of_a_start_waits_for_logins_only_so_long() {
        let mut archive = AccountArchive::default();
        assert!(!start_ready(&archive, false, COOKIE_WAIT), "nothing to send");
        archive.accounts.insert("1".into(), ArchiveEntry { active: true, sent: true, ..Default::default() });
        assert!(start_ready(&archive, false, Duration::ZERO));
        assert!(!start_ready(&archive, true, Duration::ZERO));
        assert!(start_ready(&archive, true, COOKIE_WAIT));
        archive.accounts.get_mut("1").unwrap().cookie = "c".into();
        assert!(start_ready(&archive, true, Duration::ZERO), "sent before does not matter");
    }

    #[test]
    fn the_button_sends_accounts_the_archive_does_not_know_yet() {
        let mut archive = AccountArchive::default();
        archive.accounts.insert("1".into(), ArchiveEntry { username: "Old".into(), user_id: "1".into(), cookie: "a".into(), ..Default::default() });
        let account = |name: &str, id: &str, pkg: &str| Account { username: name.into(), user_id: id.into(), package: pkg.into(), ..Default::default() };
        let cfg = Config { accounts: vec![account("Old", "1", "free.nokaA"), account("New", "2", "free.nokaB")], ..Config::default() };
        let cookies = [("free.nokaB".to_string(), "b".to_string())].into_iter().collect();
        add_current(&mut archive, &cfg, &cookies, 5);
        let text = archive_text(&archive, true);
        assert!(text.contains("username: Old\nuser_id: 1\ncookie: a\n"), "a login that can't be read now is kept: {text}");
        assert!(text.contains("username: New\nuser_id: 2\ncookie: b\n"), "{text}");
        archive.accounts.get_mut("1").unwrap().cookie.clear();
        assert_eq!(included(&archive, true), ["2"], "without its cookie it still counts as new");
        assert_eq!(included(&archive, false).len(), 2);
    }

    #[test]
    fn archive_text_has_only_login_fields() {
        let mut archive = AccountArchive::default();
        archive.accounts.insert(
            "1".into(),
            ArchiveEntry {
                username: "Name".into(),
                user_id: "1".into(),
                package: "free.nokaB".into(),
                cookie: "COOKIE".into(),
                last_seen: 0,
                active: true,
                status: "In game".into(),
                sent: false,
            },
        );
        let text = archive_text(&archive, true);
        assert!(text.contains("username: Name"));
        assert!(text.contains("user_id: 1"));
        assert!(text.contains("cookie: COOKIE"));
        assert!(!text.contains("last_seen:"));
        assert!(!text.contains("package:"));
        assert!(!text.contains("status:"));
        assert!(!text.contains("active:"));
    }

    fn base(probe: ClientState, now: Instant) -> StateInput {
        StateInput {
            probe,
            visible: false,
            idle: false,
            launch_owned: false,
            launch_timer: None,
            prev_detail: String::new(),
            restarting: false,
            restart_timer: None,
            launch_timeout: 180,
            teleport_grace: 180,
            teleport_since: None,
            backgrounded_since: None,
            starting_since: None,
            disconnect_streak: 0,
            banned: false,
            block: None,
            force_reason: None,
            now,
        }
    }

    #[test]
    fn locked_accounts_are_not_restarted() {
        use crate::locks::Block;
        let mut i = base(ClientState::Disconnected, Instant::now());
        i.disconnect_streak = 9;
        i.force_reason = Some("app closed".into());
        for (b, label) in [(Block::Locked, "Locked"), (Block::Expired, "Login expired")] {
            i.block = Some(b);
            let v = decide(&i);
            assert!(!v.trigger_rejoin && !v.online);
            assert_eq!(crate::state::account_label(v.status, &v.detail), label);
        }
        i = base(ClientState::InGame, Instant::now());
        i.block = Some(Block::Expired);
        assert!(decide(&i).online, "a client in game is left alone");
        i.block = None;
        assert!(decide(&i).online);
    }

    #[test]
    fn restart_owns_display_over_flapping_probes() {
        let now = Instant::now();
        for probe in [ClientState::InGame, ClientState::Dead, ClientState::Teleporting] {
            let mut i = base(probe, now);
            i.restarting = true;
            i.restart_timer = Some("launch 170s".into());
            let v = decide(&i);
            assert_eq!(v.status, Status::Restarting);
            assert_eq!(v.detail, "restarting");
            assert_eq!(v.timer, "launch 170s");
            assert!(!v.trigger_rejoin);
        }
    }

    #[test]
    fn launch_owned_ignores_probe_flicker() {
        let now = Instant::now();
        for probe in [ClientState::Dead, ClientState::InGame, ClientState::Disconnected] {
            let mut i = base(probe, now);
            i.launch_owned = true;
            i.prev_detail = "waiting to join".into();
            i.launch_timer = Some("launch 120s".into());
            let v = decide(&i);
            assert_eq!(v.status, Status::Launching);
            assert_eq!(v.detail, "waiting to join");
            assert!(!v.trigger_rejoin);
        }
    }

    #[test]
    fn teleport_timer_is_monotonic_across_flapping_probes() {
        let t0 = Instant::now();
        let mut i = base(ClientState::Teleporting, t0);
        let v1 = decide(&i);
        assert_eq!(v1.detail, "teleporting");
        assert_eq!(v1.timer, "teleport 180s");
        let since = v1.teleport_since.expect("teleport timer armed");

        // 5s later still Teleporting -> 175s, same anchor.
        let t5 = t0 + Duration::from_secs(5);
        i = base(ClientState::Teleporting, t5);
        i.teleport_since = Some(since);
        let v2 = decide(&i);
        assert_eq!(v2.timer, "teleport 175s");
        assert_eq!(v2.teleport_since, Some(since));

        // Probe blips to Backgrounded and Starting during the teleport; the
        // anchor must survive so the countdown never restarts at 180.
        let t8 = t0 + Duration::from_secs(8);
        let mut ib = base(ClientState::Backgrounded, t8);
        ib.teleport_since = Some(since);
        ib.visible = false;
        let vb = decide(&ib);
        assert_eq!(vb.teleport_since, Some(since));
        assert_eq!(vb.timer, "");

        let t12 = t0 + Duration::from_secs(12);
        let mut is = base(ClientState::Starting, t12);
        is.teleport_since = Some(since);
        let vs = decide(&is);
        assert_eq!(vs.detail, "teleporting");
        assert_eq!(vs.timer, "teleport 168s");
    }

    #[test]
    fn visible_floating_client_is_in_game_not_rejoined() {
        let now = Instant::now();
        let mut i = base(ClientState::Backgrounded, now);
        i.visible = true;
        let v = decide(&i);
        assert_eq!(v.status, Status::Online);
        assert_eq!(v.detail, "in game");
        assert!(!v.trigger_rejoin);
        // Hidden background gets 20s grace, then confirms offline.
        i.visible = false;
        let v1 = decide(&i);
        assert_eq!(v1.status, Status::Online);
        assert!(!v1.trigger_rejoin);
        i.backgrounded_since = Some(now - Duration::from_secs(21));
        let v2 = decide(&i);
        assert_eq!(v2.status, Status::Offline);
        assert!(v2.trigger_rejoin);
    }

    #[test]
    fn disconnect_needs_consecutive_probes() {
        let now = Instant::now();
        let mut i = base(ClientState::Disconnected, now);
        i.disconnect_streak = 1;
        let v = decide(&i);
        assert_eq!(v.status, Status::Online);
        assert!(!v.trigger_rejoin);
        i.disconnect_streak = 2;
        i.teleport_since = Some(now);
        let v = decide(&i);
        assert_eq!(v.status, Status::Offline);
        assert_eq!(v.detail, "disconnected");
        assert!(v.trigger_rejoin && v.teleport_since.is_none());
    }

    #[test]
    fn starting_expires_after_launch_timeout() {
        let now = Instant::now();
        let mut i = base(ClientState::Starting, now);
        i.starting_since = Some(now - Duration::from_secs(181));
        let v = decide(&i);
        assert_eq!(v.status, Status::Offline);
        assert!(v.trigger_rejoin);
        i.starting_since = Some(now - Duration::from_secs(30));
        let v = decide(&i);
        assert_eq!(v.status, Status::Online);
        assert!(!v.trigger_rejoin);
    }

    fn exec_watch_at(now_secs: i64) -> ExecWatch {
        ExecWatch {
            join_at: Instant::now(),
            epoch: now_secs,
            loaded: false,
            grace_secs: 0,
            extra_s: 0,
            timed_out: false,
            last_beat: None,
        }
    }

    #[test]
    fn stale_beat_before_reset_epoch_is_ignored() {
        let mut w = ExecWatch {
            join_at: Instant::now(),
            epoch: 1000,
            loaded: false,
            grace_secs: 0,
            extra_s: 0,
            timed_out: false,
            last_beat: None,
        };
        let out = w.apply_beat(Some(900), 1005, true);
        assert!(!out.loaded_now);
        assert!(w.last_beat.is_none());
    }

    #[test]
    fn executor_single_missed_heartbeat_poll_does_not_flip_loaded() {
        let mut w = exec_watch_at(1000);
        let o = w.apply_beat(Some(1000), 1000, true);
        assert!(o.loaded_now && o.just_loaded);
        // One missed/raced read 3s later must keep it loaded (no instant flip).
        let o = w.apply_beat(None, 1003, true);
        assert!(o.loaded_now && !o.just_lost);
        assert!(w.loaded);
        // Sustained silence past EXEC_STALE_SECS flips once and restarts wait.
        let o = w.apply_beat(None, 1013, true);
        assert!(o.just_lost && !w.loaded);
        assert_eq!(w.epoch, 1013);
        // The old heartbeat from before the reset cannot re-arm Loaded.
        let o = w.apply_beat(Some(1000), 1014, true);
        assert!(!o.loaded_now && !o.just_loaded);
        // A genuinely fresh beat does promote it again.
        let o = w.apply_beat(Some(1013), 1015, true);
        assert!(o.loaded_now && o.just_loaded);
    }

    #[test]
    fn executor_never_loaded_reaches_timeout_without_any_beat() {
        let mut w = exec_watch_at(1000);
        for s in 0..15 {
            let o = w.apply_beat(None, 1000 + s, true);
            assert!(!o.loaded_now && !o.just_loaded && !o.just_lost);
        }
        assert!(!w.loaded);
        assert!(w.last_beat.is_none());
    }
}

#[cfg(test)]
mod adopt_tests {
    use super::*;
    use crate::device::ClientState;
    use crate::logscan::LogState;

    #[test]
    fn adopted_clients_are_seeded_per_pad_once() {
        ADOPTED.lock().unwrap().clear();
        ADOPTED.lock().unwrap().push(("PAD1".into(), "free.nokaA".into(), ClientState::Starting));
        ADOPTED.lock().unwrap().push(("PAD2".into(), "free.nokaB".into(), ClientState::Teleporting));
        let mut views = std::collections::HashMap::new();
        seed_adopted("PAD1", &mut views, 1000.0);
        // A live client with pruned log history counts as in game, anchored now.
        let v = views.get("free.nokaA").expect("seeded");
        assert_eq!(v.state, LogState::InGame);
        assert_eq!(v.join_epoch, 1000.0);
        assert!(!views.contains_key("free.nokaB"), "other pad untouched");
        assert!(!adoption_pending("PAD1", "free.nokaA"));
        assert!(adoption_pending("PAD2", "free.nokaB"));
        // Drained: a second pass does not overwrite a live view.
        views.get_mut("free.nokaA").unwrap().state = LogState::Disconnected;
        seed_adopted("PAD1", &mut views, 2000.0);
        assert_eq!(views["free.nokaA"].state, LogState::Disconnected);
        let mut v2 = std::collections::HashMap::new();
        seed_adopted("PAD2", &mut v2, 1000.0);
        assert_eq!(v2["free.nokaB"].state, LogState::Teleporting);
        assert!(v2["free.nokaB"].teleporting);
    }
}

#[cfg(test)]
mod logout_tests {
    use super::*;

    #[test]
    fn a_restart_finds_its_row_and_leaves_closed_clients_alone() {
        let account = |n: &str| Account { username: n.into(), package: format!("free.noka{n}"), ..Default::default() };
        let shared: SharedRef = Default::default();
        lock(&shared).accounts = ["A", "B"].map(|n| crate::model::AccountRuntime::new(account(n))).into();
        for rt in &mut lock(&shared).accounts {
            rt.status = Status::Restarting;
            rt.restarting = true;
        }
        assert_eq!(wanted_row(&shared, &account("B")), Some(1));
        let owner = RestartOwner { shared: shared.clone(), account: account("B") };
        // A is logged out meanwhile.
        lock(&shared).accounts.remove(0);
        assert_eq!(wanted_row(&shared, &account("B")), Some(0));
        assert_eq!(wanted_row(&shared, &account("A")), None);
        drop(owner);
        assert!(!lock(&shared).accounts[0].restarting);
        // Closed by hand.
        lock(&shared).accounts[0].status = Status::Idle;
        assert_eq!(wanted_row(&shared, &account("B")), None);
    }

    #[test]
    fn a_scan_that_overlaps_a_log_out_is_not_saved() {
        let _turn = FLAG_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let before = logout_mark();
        assert!(before.is_some());
        assert_eq!(logout_mark(), before);
        let first = LogoutPause::begin();
        assert_eq!(logout_mark(), None);
        let second = LogoutPause::begin();
        drop(first);
        // The other log out is still running.
        assert_eq!(logout_mark(), None);
        assert!(LOGOUT_IN_PROGRESS.load(Ordering::SeqCst));
        drop(second);
        assert!(!LOGOUT_IN_PROGRESS.load(Ordering::SeqCst));
        // Begun before, finished after: the mark tells.
        assert!(logout_mark().is_some() && logout_mark() != before);
    }
}
