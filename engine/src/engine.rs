//! Monitoring engine: the worker thread that polls presence, relaunches dropped
//! clients and keeps the dashboard's data fresh.
//!
//! Design rules learned the hard way:
//! - Never join the worker from the UI thread (it can be inside a 150 s cloud
//!   round trip, which froze the window). `Engine::stop_async` hands the join to
//!   a throwaway thread.
//! - Never wait for one account before starting the next: launches are batched
//!   per device and nobody blocks on presence during startup.
//! - Every sleep and presence probe must honour the stop flag.

use crate::device::{join_command, run_script, truncate};
use crate::model::{fmt_duration, Account, Config, Level, Status};
use crate::apis::{self, Webhook};
use crate::state::{self, lock, log, set_status, SharedRef};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

// --- rejoin guards, ported from RoALT's instances/rejoin.rs -----------------
const WAVE_K: usize = 3;
const WAVE_WINDOW: Duration = Duration::from_secs(30);
const OUTAGE_PAUSE: Duration = Duration::from_secs(300);
const REJOIN_COOLDOWN: Duration = Duration::from_secs(15);
const TELEMETRY_EVERY: Duration = Duration::from_secs(30);
/// A running executor rewrites its heartbeat every 0.5s. If it goes silent
/// longer than this while the client is in game, mark it Not Loaded.
const EXEC_STALE_SECS: i64 = 12;

/// Set while manual Logout / Logout all is stopping clients and launching the
/// login page. Engine actions and spawned restart threads must stay out of the
/// way so a stale deep link cannot overwrite the login page.
pub static LOGOUT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

struct Guard {
    drops: VecDeque<(Instant, usize)>,
    paused_until: Option<Instant>,
    last_rejoin: Vec<Option<Instant>>,
}

impl Guard {
    fn new(accounts: usize) -> Self {
        Self {
            drops: VecDeque::new(),
            paused_until: None,
            last_rejoin: vec![None; accounts],
        }
    }

    fn record_drop(&mut self, idx: usize, now: Instant) -> bool {
        self.drops.push_back((now, idx));
        while let Some(front) = self.drops.front() {
            if now.duration_since(front.0) > WAVE_WINDOW {
                self.drops.pop_front();
            } else {
                break;
            }
        }
        let mut distinct: Vec<usize> = self.drops.iter().map(|(_, i)| *i).collect();
        distinct.sort_unstable();
        distinct.dedup();
        if distinct.len() >= WAVE_K {
            self.paused_until = Some(now + OUTAGE_PAUSE);
            self.drops.clear();
            return true;
        }
        false
    }

    fn paused(&self, now: Instant) -> Option<Duration> {
        self.paused_until
            .filter(|t| now < *t)
            .map(|t| t.duration_since(now))
    }

    fn ready(&self, idx: usize, now: Instant) -> bool {
        match self.last_rejoin.get(idx).copied().flatten() {
            Some(t) => now.duration_since(t) >= REJOIN_COOLDOWN,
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
    pub fn start(cfg: Config, shared: SharedRef) -> Self {
        {
            let mut s = lock(&shared);
            s.config = cfg;
            s.running = true;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let shared = shared.clone();
            let stop = stop.clone();
            thread::spawn(move || run(shared, stop))
        };
        Self {
            stop,
            handle: Some(handle),
        }
    }

    /// Ask the worker to finish. It exits within one 500 ms tick.
    pub fn signal_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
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

fn jitter() -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    Duration::from_millis((nanos % 900) as u64)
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
    match inp.probe {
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
                detail: if confirmed { "offline".into() } else { "disconnected".into() },
                timer: String::new(),
                online: !confirmed,
                trigger_rejoin: confirmed,
                teleport_since: keep_teleport,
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

fn run(shared: SharedRef, stop: Arc<AtomicBool>) {
    log(&shared, Level::Info, "engine started");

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
    let mut last_full_kill = Instant::now();

    // Put the heartbeat script where the executor will run it, on every
    // autoexec folder this phone has (names differ per executor).
    {
        let pad = cfg.pad_code.clone();
        let n = crate::device::install_heartbeat_script(&cfg, &pad);
        if n > 0 {
            log(
                &shared,
                Level::Ok,
                format!("executor heartbeat installed in {n} autoexec folder(s)"),
            );
        } else {
            log(&shared, Level::Warn, "no autoexec folder found - executor check disabled");
        }
    }

    // Fire every client now; nothing waits for a slow account.
    launch_all(&cfg, &shared, &stop);

    {
        let mut s = lock(&shared);
        state::record_sample(&mut s);
    }
    let telemetry_busy = Arc::new(AtomicBool::new(false));
    let mut last_telemetry = Instant::now();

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
        // Account changes on the phone (another login, a new client package)
        // are picked up here too, not only while the UI is polling.
        #[cfg(target_os = "android")]
        crate::jni_bridge::sync_accounts(&shared);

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

        // Everything with a user id and a place, in one batched presence call.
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
            let pkgs: Vec<String> = cfg
                .accounts
                .iter()
                .map(|a| a.package_or_default().to_string())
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
            let kill = crate::device::kill_all_script(&pkgs);
            let fg_script = crate::device::monke_foreground_script();
            let _ = crate::device::run_script(
                &cfg,
                &cfg.pad_code,
                &format!("{fg_script}; {kill}"),
            );
            guard = Guard::new(snapshot(&shared).len());
            exec_watch.clear();
            prev_session.clear();
            launch_all(&cfg, &shared, &stop);
            continue;
        }

        // Roblox's public presence API is unusable without a signed-in session
        // (403 code 4): the state comes from each client's own log file
        // (pidof for dead, join/stage/disconnect markers for in game vs not).
        // See device::client_probes.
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
            // Per-client watchers: every account is probed on its own thread,
            // so one slow/hung shell call never delays or mis-reports another
            // client. monke_foreground is also resolved per pad in parallel.
            let mut pads: Vec<String> = by_pad.iter().map(|(p, _)| p.clone()).collect();
            pads.sort();
            pads.dedup();
            let fg_map: std::sync::Mutex<
                std::collections::HashMap<String, (String, Vec<String>)>,
            > = std::sync::Mutex::new(std::collections::HashMap::new());
            let probe_map: std::sync::Mutex<
                std::collections::HashMap<i64, Result<crate::device::ClientProbe, String>>,
            > = std::sync::Mutex::new(std::collections::HashMap::new());
            std::thread::scope(|scope| {
                for pad in &pads {
                    let cfg_c = cfg.clone();
                    let pad_c = pad.clone();
                    let fg_ref = &fg_map;
                    scope.spawn(move || {
                        let v = crate::device::foreground_state(&cfg_c, &pad_c);
                        fg_ref
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(pad_c, v);
                    });
                }
                for (pad, items) in &by_pad {
                    for (id, pkg) in items {
                        let cfg_c = cfg.clone();
                        let pad_c = pad.clone();
                        let pkg_c = pkg.clone();
                        let id_c = *id;
                        let probe_ref = &probe_map;
                        scope.spawn(move || {
                            let r = crate::device::client_probes(&cfg_c, &pad_c, &[pkg_c.clone()])
                                .map(|m| m.get(&pkg_c).cloned().unwrap_or_default());
                            probe_ref
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(id_c, r);
                        });
                    }
                }
            });
            let fg_by_pad = fg_map.into_inner().unwrap_or_else(|e| e.into_inner());
            let probes = probe_map.into_inner().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();

            // Read heartbeats once per cycle for every watched account.
            let watched_users: Vec<String> = exec_watch
                .keys()
                .filter_map(|id| {
                    targets
                        .iter()
                        .find(|(_, a)| a.user_id.trim().parse::<i64>().ok() == Some(*id))
                        .map(|(_, a)| a.username.clone())
                })
                .collect();
            let beats = if watched_users.is_empty() {
                std::collections::HashMap::new()
            } else {
                crate::device::read_heartbeats(&cfg, &cfg.pad_code, &watched_users)
            };
            let now_secs = now_epoch();

            for (pad, items) in by_pad {
                let (_fg_activity, visible_clients) =
                    fg_by_pad.get(&pad).cloned().unwrap_or_default();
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
                    let st = probe.state;
                    let in_game_probe = st == crate::device::ClientState::InGame;

                    // Arm the executor check once per join session.
                    if cfg.exec_check && probe.join_line > 0 && (in_game_probe || visible) {
                        let key = format!("{}:{}", probe.log_name, probe.join_line);
                        let prev_key = prev_session.get(&id).cloned();
                        let new_session = prev_key.as_deref() != Some(key.as_str());
                        if new_session || !exec_watch.contains_key(&id) {
                            let same_log = prev_key
                                .as_deref()
                                .map(|k| k.starts_with(&format!("{}:", probe.log_name)))
                                .unwrap_or(false);
                            let previously_loaded = same_log
                                && exec_watch.get(&id).map(|w| w.loaded).unwrap_or(false);
                            if new_session {
                                prev_session.insert(id, key);
                            }
                            crate::device::clear_heartbeats(
                                &cfg,
                                &cfg.pad_code,
                                &[username.clone()],
                            );
                            let grace = if previously_loaded { 10 } else { 0 };
                            exec_watch.insert(
                                id,
                                ExecWatch {
                                    join_at: now,
                                    epoch: now_secs,
                                    loaded: false,
                                    grace_secs: grace,
                                    extra_s: 0,
                                    timed_out: false,
                                    last_beat: None,
                                },
                            );
                            {
                                let mut g = lock(&shared);
                                if let Some(rt) = g.accounts.get_mut(idx) {
                                    rt.exec = if grace > 0 { Some(true) } else { None };
                                    rt.timer.clear();
                                }
                            }
                            log(
                                &shared,
                                Level::Info,
                                format!(
                                    "{pkg}: joined place {} - {} ({}s)",
                                    probe.place_id,
                                    if grace > 0 {
                                        "verifying executor"
                                    } else {
                                        "checking executor"
                                    },
                                    cfg.exec_wait_s
                                ),
                            );
                        }
                    }

                    // Executor heartbeat state: only a confirmed in-game client
                    // losing its heartbeat flips Loaded -> Not Loaded.
                    let mut exec_loaded_now = false;
                    if cfg.exec_check {
                        if let Some(w) = exec_watch.get_mut(&id) {
                            let beat_t = beats.get(&username).map(|b| b.t);
                            let out = w.apply_beat(beat_t, now_secs, in_game_probe);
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

                    let streak = if st == crate::device::ClientState::Disconnected {
                        let c = disconnect_confirm.entry(id).or_insert(0);
                        *c = c.saturating_add(1);
                        *c
                    } else {
                        disconnect_confirm.remove(&id);
                        0
                    };

                    let (
                        old_status,
                        old_detail,
                        launch_since,
                        tele_since,
                        bg_since,
                        start_since,
                        restarting,
                        launch_extra,
                    ) = {
                        let g = lock(&shared);
                        let Some(rt) = g.accounts.get(idx) else { continue };
                        (
                            rt.status,
                            rt.detail.clone(),
                            rt.launching_since,
                            rt.disconnect_since,
                            rt.backgrounded_since,
                            rt.starting_since,
                            rt.restarting,
                            rt.launch_extra_s,
                        )
                    };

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
                        restarting,
                        restart_timer,
                        launch_timeout: cfg.launch_timeout,
                        teleport_grace: cfg.teleport_grace_s,
                        teleport_since: tele_since,
                        backgrounded_since: bg_since,
                        starting_since: start_since,
                        disconnect_streak: streak,
                        now,
                    };
                    let view = decide(&inp);

                    // Executor pill + countdown: deterministic from the watch,
                    // independent of probe flapping (teleport/background).
                    let mut exec_flag: Option<bool> = None;
                    let mut exec_timer = String::new();
                    if cfg.exec_check && view.status == Status::Online {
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
                                    } else if w.extra_s < cfg.exec_wait_s
                                        && crate::device::client_log_active(&cfg, &pad, &pkg, 45)
                                    {
                                        let add = cfg.exec_wait_s.min(120);
                                        w.extra_s = w.extra_s.saturating_add(add);
                                        log(
                                            &shared,
                                            Level::Info,
                                            format!(
                                                "{}: still loading (log active) - extending executor wait by {}s",
                                                username, add
                                            ),
                                        );
                                        exec_timer = format!(
                                            "exec {}s",
                                            cfg.exec_wait_s + w.extra_s - elapsed
                                        );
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
                        if let Some(rt) = g.accounts.get_mut(idx) {
                            if rt.status != view.status {
                                rt.online_since = if view.status == Status::Online {
                                    Some(now)
                                } else {
                                    None
                                };
                            }
                            rt.status = view.status;
                            rt.detail = view.detail.clone();
                            rt.timer = final_timer;
                            rt.exec = if cfg.exec_check { exec_flag } else { None };
                            rt.disconnect_since = view.teleport_since;
                            rt.backgrounded_since = view.backgrounded_since;
                            rt.starting_since = view.starting_since;
                            if view.online {
                                rt.failures = 0;
                            }
                            rt.last_check = Some(now);
                        }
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
                                    "{}: {} [log={} place={}]",
                                    pkg,
                                    match (view.status, view.detail.as_str()) {
                                        (_, "in game") => "in game",
                                        (_, "teleporting") => "teleporting",
                                        (_, "backgrounded") => "backgrounded (app switched)",
                                        (_, "starting") => "starting",
                                        (_, "disconnected") => "not in a game",
                                        (Status::Offline, _) => "not running",
                                        _ => view.detail.as_str(),
                                    },
                                    probe.log_name,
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
                        .unwrap_or(false);
                    if view.trigger_rejoin || exec_timed_out {
                        let can = {
                            let mut g = lock(&shared);
                            match g.accounts.get_mut(idx) {
                                Some(rt) => {
                                    let ok = !rt.restarting
                                        && rt.status != Status::Idle
                                        && rt.status != Status::Launching;
                                    if ok {
                                        rt.restarting = true;
                                        rt.status = Status::Restarting;
                                        rt.detail = if exec_timed_out && !view.trigger_rejoin {
                                            "executor not loaded".into()
                                        } else {
                                            "restarting".into()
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
                            if guard.ready(idx, now) {
                                guard.mark(idx, now);
                                if view.trigger_rejoin && !exec_timed_out {
                                    let attempt = {
                                        let mut g = lock(&shared);
                                        g.accounts
                                            .get_mut(idx)
                                            .map(|rt| {
                                                rt.failures = rt.failures.saturating_add(1);
                                                rt.failures
                                            })
                                            .unwrap_or(1)
                                    };
                                    if attempt == 1 {
                                        crate::notify::notify(
                                            "Monke Tool · offline",
                                            &format!(
                                                "{} dropped — rejoining",
                                                display_name(&account)
                                            ),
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
                                let idx2 = idx;
                                let cfg2 = cfg.clone();
                                let shared2 = shared.clone();
                                let stop2 = stop.clone();
                                let account2 = account.clone();
                                let server2 = cfg.effective_server(&account);
                                thread::spawn(move || {
                                    let agent = apis::agent();
                                    restart(
                                        &cfg2, &shared2, idx2, &account2, &server2, &agent,
                                        &stop2,
                                    );
                                });
                            } else {
                                // Cooldown: drop ownership so the UI never sits
                                // on Restarting while nothing is spawning.
                                let mut g = lock(&shared);
                                if let Some(rt) = g.accounts.get_mut(idx) {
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

        // Device telemetry, sampled off-thread so presence stays responsive.
        if last_telemetry.elapsed() >= TELEMETRY_EVERY
            && !telemetry_busy.swap(true, Ordering::Relaxed)
        {
            last_telemetry = Instant::now();
            let shared2 = shared.clone();
            let stop2 = stop.clone();
            let busy = telemetry_busy.clone();
            thread::spawn(move || {
                collect_telemetry(&shared2, &stop2);
                busy.store(false, Ordering::Relaxed);
            });
        }

        // Poll faster while an executor heartbeat is still pending so the
        // Loaded badge appears within ~1s of the heartbeat file being written.
        let poll = cfg.poll_secs.clamp(1, 60);
        let sleep_secs = if exec_watch.values().any(|w| !w.loaded) {
            poll.min(1)
        } else {
            poll
        };
        if !sleep_interruptible(&stop, sleep_secs as f32) {
            break;
        }
    }

    {
        let mut s = lock(&shared);
        s.running = false;
    }
    // Keep the last state briefly for the dashboard; it goes stale on its own.
    state::write_runtime_state(&shared);
    log(&shared, Level::Info, "engine stopped");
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
            Err(e) => rows.push(state::Telemetry {
                pad_code: pad.clone(),
                name,
                error: e,
                checked_at: Some(Instant::now()),
                history: prev.map(|p| p.history.clone()).unwrap_or_default(),
                ..Default::default()
            }),
        }
    }
    let mut s = lock(shared);
    s.telemetry = rows;
    crate::state::wake();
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

/// Public entry: marks the queue as Launching right away and runs the serial
/// launch loop on its own thread so the engine keeps polling and the UI keeps
/// updating per client during the initial launch.
fn launch_all(cfg: &Config, shared: &SharedRef, stop: &Arc<AtomicBool>) {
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
        set_status(shared, idx, Status::Launching, "queued");
    }
    LAUNCH_QUEUE_ACTIVE.store(true, Ordering::Relaxed);
    let cfg2 = cfg.clone();
    let shared2 = shared.clone();
    let stop2 = stop.clone();
    thread::spawn(move || {
        let _guard = LaunchQueueGuard;
        launch_worker(cfg2, shared2, stop2);
    });
}

fn launch_worker(cfg: Config, shared: SharedRef, stop: Arc<AtomicBool>) {
    let cfg = &cfg;
    let shared = &shared;
    let stop = &stop;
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
            queue.push((*idx, acc.clone(), server));
        }

        if queue.is_empty() {
            continue;
        }

        // Arrange AppCloner floating windows into fixed 2x2 grid slots
        // (TL, TR, BL, BR) on their next launch/restart.
        crate::device::apply_window_layout(cfg, &pad);

        // One kill pass up front, then a launch per account.
        if cfg.kill_all_before_launch {
            let mut packages: Vec<&str> = queue
                .iter()
                .map(|(_, acc, _)| acc.package_or_default())
                .collect();
            packages.sort_unstable();
            packages.dedup();
            let pkg_names: Vec<String> = packages.iter().map(|p| p.to_string()).collect();
            let kill = crate::device::kill_all_script(&pkg_names);
            let away = crate::device::monke_foreground_script();
            let _ = run_script(cfg, &pad, &format!("{away}; {kill}"));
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
        for (idx, _, _) in &queue {
            set_status(shared, *idx, Status::Launching, "queued");
        }

        let launch_wait = cfg.launch_wait_s.clamp(1, 120);
        for (idx, acc, server) in queue.iter() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            while LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                if !sleep_interruptible(stop, 0.5) {
                    return;
                }
            }
            if stop.load(Ordering::Relaxed) {
                return;
            }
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
            let script = format!(
                "{}; for i in $(seq 1 {launch_wait}); do [ -n \"$(pidof {pkg})\" ] && break; sleep 1; done; pidof {pkg}",
                crate::device::launch_sequence(cfg, pkg, server)
            );
            match run_script(cfg, &pad, &script) {
                Ok(out) if !out.trim().is_empty() => {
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
                    crate::notify::notify(
                        "Monke Tool",
                        &format!("Launch failed: {}", truncate(&e, 90)),
                    );
                    continue;
                }
            }

            // No fixed gap: the next client only starts once this one is
            // actually in a game. Bounded by launch_timeout, but extended in
            // chunks while the client's own log is still making progress.
            let base = cfg.launch_timeout.clamp(5, 900) as u64;
            let mut deadline = Instant::now() + Duration::from_secs(base);
            let mut joined = false;
            let mut join_failed = false;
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
                let st = crate::device::client_states(cfg, &pad, &[pkg.to_string()])
                    .ok()
                    .and_then(|m| m.get(pkg).copied())
                    .unwrap_or(crate::device::ClientState::Dead);
                if st == crate::device::ClientState::InGame {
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
                    let still_loading = crate::device::client_log_active(cfg, &pad, pkg, 45);
                    let extra = {
                        let g = lock(shared);
                        g.accounts
                            .get(*idx)
                            .map(|rt| rt.launch_extra_s)
                            .unwrap_or(0)
                    };
                    if still_loading && extra < cfg.launch_timeout {
                        let add = cfg.launch_timeout.min(120);
                        {
                            let mut g = lock(shared);
                            if let Some(rt) = g.accounts.get_mut(*idx) {
                                rt.launch_extra_s = rt.launch_extra_s.saturating_add(add);
                            }
                        }
                        log(
                            shared,
                            Level::Info,
                            format!(
                                "{}: {} still loading (log active) - extending launch wait by {}s",
                                display_name(acc),
                                pkg,
                                add
                            ),
                        );
                        deadline = Instant::now() + Duration::from_secs(add);
                        dead_since = None;
                        continue;
                    }
                    break;
                }
                if !sleep_interruptible(stop, cfg.poll_secs.clamp(1, 60) as f32) {
                    return;
                }
            }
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

/// Clears the restart ownership flag however the worker exits, so the state
/// resolver is never stuck on Restarting.
struct RestartOwner {
    shared: SharedRef,
    idx: usize,
}
impl Drop for RestartOwner {
    fn drop(&mut self) {
        {
            let mut g = lock(&self.shared);
            if let Some(rt) = g.accounts.get_mut(self.idx) {
                rt.restarting = false;
            }
        }
        crate::state::wake();
    }
}

fn restart(
    cfg: &Config,
    shared: &SharedRef,
    idx: usize,
    account: &Account,
    server: &str,
    agent: &ureq::Agent,
    stop: &Arc<AtomicBool>,
) {
    if stop.load(Ordering::Relaxed) || LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
        return;
    }
    let still_configured = {
        let g = lock(shared);
        g.accounts.iter().any(|rt| {
            rt.account.username.eq_ignore_ascii_case(&account.username)
                && rt.account.package_or_default() == account.package_or_default()
        })
    };
    if !still_configured {
        return;
    }
    let pad = cfg.effective_pad(account);
    let package = account.package_or_default().to_string();
    // Own the visible state from here until this worker returns.
    let _owner = RestartOwner { shared: shared.clone(), idx };
    {
        let mut g = lock(shared);
        if let Some(rt) = g.accounts.get_mut(idx) {
            rt.restarting = true;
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
    crate::device::apply_window_layout(cfg, &pad);
    match run_script(cfg, &pad, &join_command(cfg, &package, server, true)) {
        Ok(_) => {
            if LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
                return;
            }
            let still_configured = {
                let g = lock(shared);
                g.accounts.iter().any(|rt| {
                    rt.account.username.eq_ignore_ascii_case(&account.username)
                        && rt.account.package_or_default() == account.package_or_default()
                })
            };
            if !still_configured {
                return;
            }
            {
                let mut s = lock(shared);
                if let Some(rt) = s.accounts.get_mut(idx) {
                    rt.restarts += 1;
                }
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
            let _ = apis::send_webhook(
                agent,
                Webhook {
                    url: &cfg.webhook_url,
                    title: "Monke Tool · rejoin",
                    description: &format!(
                        "**{}** restarted into `{}`",
                        display_name(account),
                        server
                    ),
                    color: 0xF5_A6_23,
                },
            );
            wait_online(cfg, shared, idx, account, agent, stop);
        }
        Err(e) => {
            set_status(shared, idx, Status::Error, e.clone());
            log(
                shared,
                Level::Error,
                format!("{} restart failed: {e}", display_name(account)),
            );
        }
    }
}

/// Poll presence until the account is in a game, the timeout expires, or we stop.
/// A freshly relaunched client that reports Disconnected (stuck join error,
/// e.g. Roblox Join Error 529) or Dead for consecutive polls is not coming
/// back by waiting: let the engine kill and relaunch it right away instead of
/// sitting in Restarting until `launch_timeout` (plus log-active extensions).
fn wait_poll_failed(st: crate::device::ClientState) -> bool {
    matches!(
        st,
        crate::device::ClientState::Disconnected | crate::device::ClientState::Dead
    )
}

fn wait_online(
    cfg: &Config,
    shared: &SharedRef,
    idx: usize,
    account: &Account,
    agent: &ureq::Agent,
    stop: &Arc<AtomicBool>,
) {
    let step = cfg.poll_secs.clamp(1, 10) as f32;
    let pkg = account.package_or_default().to_string();
    let pad = cfg.effective_pad(account);
    let launch_started = Instant::now();
    let mut deadline = launch_started + Duration::from_secs(cfg.launch_timeout);
    let mut bad_streak: u32 = 0;
    loop {
        if !sleep_interruptible(stop, step) {
            return;
        }
        if LOGOUT_IN_PROGRESS.load(Ordering::Relaxed) {
            return;
        }
        let still_configured = {
            let g = lock(shared);
            g.accounts.iter().any(|rt| {
                rt.account.username.eq_ignore_ascii_case(&account.username)
                    && rt.account.package_or_default() == pkg
            })
        };
        if !still_configured {
            return;
        }
        let st = crate::device::client_states(cfg, &pad, &[pkg.clone()])
            .ok()
            .and_then(|m| m.get(&pkg).copied())
            .unwrap_or(crate::device::ClientState::Dead);
        if wait_poll_failed(st) && launch_started.elapsed() >= Duration::from_secs(8) {
            bad_streak += 1;
            if bad_streak >= 2 {
                log(
                    shared,
                    Level::Warn,
                    format!(
                        "{}: client is not joining (state={:?}) after {}s - killing and relaunching",
                        display_name(account),
                        st,
                        launch_started.elapsed().as_secs()
                    ),
                );
                return;
            }
        } else if !wait_poll_failed(st) {
            bad_streak = 0;
        }
        if st == crate::device::ClientState::InGame {
            // Resolver sets Online on its next tick; only announce here.
            log(
                shared,
                Level::Ok,
                format!("{} is online", display_name(account)),
            );
            crate::notify::notify(
                "Monke Tool · online",
                &format!("{} is back online", display_name(account)),
            );
            let _ = apis::send_webhook(
                agent,
                Webhook {
                    url: &cfg.webhook_url,
                    title: "Monke Tool · online",
                    description: &format!("**{}** is back online", display_name(account)),
                    color: 0x2E_CC_71,
                },
            );
            return;
        }
        if Instant::now() >= deadline {
            let extra = {
                let g = lock(shared);
                g.accounts
                    .get(idx)
                    .map(|rt| rt.launch_extra_s)
                    .unwrap_or(0)
            };
            if bad_streak == 0
                && extra < cfg.launch_timeout
                && crate::device::client_log_active(cfg, &pad, &pkg, 45)
            {
                let add = cfg.launch_timeout.min(120);
                {
                    let mut g = lock(shared);
                    if let Some(rt) = g.accounts.get_mut(idx) {
                        rt.launch_extra_s = rt.launch_extra_s.saturating_add(add);
                    }
                }
                log(
                    shared,
                    Level::Info,
                    format!(
                        "{}: still loading (log active) - extending rejoin wait by {}s",
                        display_name(account),
                        add
                    ),
                );
                deadline = Instant::now() + Duration::from_secs(add);
                continue;
            }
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
    let pad = cfg.effective_pad(&account);
    state::log(
        &shared,
        Level::Action,
        format!("manual rejoin requested for {}", display_name(&account)),
    );
    {
        let mut s = state::lock(&shared);
        if let Some(rt) = s.accounts.get_mut(idx) {
            if rt.restarting || rt.status == Status::Restarting {
                drop(s);
                state::log(&shared, Level::Warn, "rejoin already in progress");
                return;
            }
            rt.restarting = true;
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
    let _ = pad;
    // Run the actual restart on a worker thread; the state resolver owns the
    // display while `restarting` is set, so nothing else can flip it back.
    thread::spawn(move || {
        let agent = apis::agent();
        let stop = Arc::new(AtomicBool::new(false));
        restart(&cfg, &shared, idx, &account, &server, &agent, &stop);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::ClientState;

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
            now,
        }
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
        let v = decide(&i);
        assert_eq!(v.status, Status::Offline);
        assert!(v.trigger_rejoin);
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
    fn rejoin_wait_aborts_promptly_on_failed_join_states() {
        // Stuck Join Error 529 -> probe reports Disconnected; process gone -> Dead.
        assert!(wait_poll_failed(ClientState::Disconnected));
        assert!(wait_poll_failed(ClientState::Dead));
        // Slow but healthy startup states must keep waiting.
        assert!(!wait_poll_failed(ClientState::Starting));
        assert!(!wait_poll_failed(ClientState::InGame));
        assert!(!wait_poll_failed(ClientState::Teleporting));
        assert!(!wait_poll_failed(ClientState::Backgrounded));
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
