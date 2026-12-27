//! Roblox log interpretation: one line in, one session state out.
//!
//! `device::client_probes` feeds the client's Roblox logcat lines (tag
//! `Roblox`, payload starting with the ISO timestamp CSV) into `parse_line`,
//! then `fold` walks the events in log order and returns what the client is
//! doing. Pure functions only - no device access - so the state machine is
//! unit-tested against real log lines captured from the phones.

/// What one Roblox log line means for the session.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// `setStage: (stage:Name)` for a stage other than UGCGame.
    Stage(String),
    /// `! Joining game '<session>' place <N>`.
    Join { session: String, place: String },
    /// `Server RobloxGitHash` or `setStage: (stage:UGCGame)` after a join.
    Ready,
    /// Any teleport handshake marker (doTeleport, Teleported., ...).
    /// The game server answered the join.
    Connected,
    /// `begins` = a new teleport, not a later step of one.
    Teleport { begins: bool },
    /// Old or new connection cleanup (Client:Disconnect, MegaReplicator).
    /// `done` = the last step of it.
    Teardown { done: bool },
    /// Explicit connection failure or a counted disconnect code.
    Disconnect { code: Option<u32>, text: String },
    /// Permanently banned from the experience.
    Ban,
    /// App sent to the background (not a drop).
    Background,
    /// Teleport could not start or could not complete.
    TeleportFail,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogEvent {
    /// Logcat epoch seconds (ordering clock across polls).
    pub epoch: f64,
    /// Roblox's own elapsed-seconds field (ordering clock inside one log).
    pub elapsed: f64,
    pub kind: EventKind,
}

/// How a numeric disconnect code should be treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeClass {
    /// Clean client-side disconnect (`reason: 0`).
    Clean,
    /// Roblox kick/disconnect code (2xx: 267 kicked, 277, ...).
    Kick,
    /// HTTP 4xx noise (asset/API failures).
    Transport,
    /// HTTP 500-509 server noise (one failed request).
    Server,
    /// Join failure (510-599, e.g. 529).
    JoinError,
    /// Anything else: not a disconnect signal.
    Other,
}

pub fn classify_code(code: u32) -> CodeClass {
    if code == 0 {
        CodeClass::Clean
    } else if code / 100 == 2 {
        CodeClass::Kick
    } else if (400..500).contains(&code) {
        CodeClass::Transport
    } else if (500..510).contains(&code) {
        CodeClass::Server
    } else if (510..600).contains(&code) || (769..775).contains(&code) {
        CodeClass::JoinError
    } else {
        CodeClass::Other
    }
}

/// Session state derived from the log.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LogState {
    #[default]
    Starting,
    InGame,
    Teleporting,
    Backgrounded,
    Disconnected,
    Banned,
}

/// Everything the engine needs from one client's log.
#[derive(Clone, Debug, Default)]
pub struct SessionView {
    pub state: LogState,
    pub place: String,
    pub session: String,
    pub join_epoch: f64,
    pub ready_epoch: f64,
    pub join_elapsed: Option<f64>,
    pub ready_elapsed: Option<f64>,
    pub teleporting: bool,
    pub join_pending: bool,
    pub bg_leave: bool,
    pub banned: bool,
    pub ugc_no_join: Option<f64>,
    /// The connection ended for good (kick, lost connection, failed teleport).
    /// Only a new join or a new teleport clears it.
    pub dropped: bool,
    /// Joined, but the game server has not answered yet.
    pub connecting: bool,
    /// Epoch of an error that may be the old server's after a teleport, else 0.
    pub doubt: f64,
    /// Epoch of what made this Disconnected.
    pub error_epoch: f64,
    /// The current or coming session was reached by a teleport.
    pub by_teleport: bool,
    /// A teleport's old connection has not finished closing.
    pub old_open: bool,
    /// Newest counted disconnect seen in this scan (one-shot events).
    pub last_disconnect: Option<Disconnect>,
    /// Epoch of the newest log line folded so far (quiet-log clock).
    pub last_epoch: f64,
    /// Set by the resume pass, not read from the log; cleared by the next poll.
    pub adopted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disconnect {
    pub epoch: f64,
    pub code: Option<u32>,
    pub text: String,
}

/// A teardown marker within this many elapsed seconds of the new server's
/// ready marker is the old connection cleaning up after a slow teleport.
const STALE_TEARDOWN_SECS: f64 = 10.0;
/// A join that reaches UGCGame without a join line and stays quiet this long
/// is a failed join (529 / expired session) rather than a slow load.
const STUCK_JOIN_QUIET_SECS: f64 = 20.0;
const STUCK_JOIN_PAST_UGC_SECS: f64 = 15.0;
/// The server answers a join within 2 s in every log seen. Without an answer
/// Roblox ends up on "Connection Failed" (279), before any script can run.
const NO_ANSWER_SECS: f64 = 20.0;

/// An error between a teleport and this long after the arrival may come from the
/// old server, whose connection ends while the new one is already in use (up to
/// 14 s after the join in the logs seen).
const SETTLE_SECS: f64 = 30.0;
/// Such an error counts once nothing has explained it for this long. A teleport
/// took up to 16 s from the old connection's end to the new join.
const DOUBT_SECS: f64 = 20.0;
/// Log tags of parts whose connections are not the game's.
const OTHER_SERVICES: [&str; 6] = ["http", "websocket", "asset", "audio", "voice", "telemetry"];

fn lower(line: &str) -> String {
    line.to_ascii_lowercase()
}

/// Text after the `[FLog::Tag]` bracket, or the whole line without one.
fn message_of(payload: &str) -> &str {
    if let Some(open) = payload.find("Log::") {
        if let Some(close) = payload[open..].find("] ") {
            return &payload[open + close + 2..];
        }
    }
    payload
}

fn number_after(text: &str, keys: &[&str]) -> Option<u32> {
    let hay = lower(text);
    for key in keys {
        if let Some(pos) = hay.find(key) {
            let tail = &hay[pos + key.len()..];
            let digits: String = tail
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                return Some(n);
            }
        }
    }
    None
}

fn quoted<'a>(text: &'a str) -> Option<&'a str> {
    let start = text.find('\'')? + 1;
    let end = text[start..].find('\'')? + start;
    Some(&text[start..end])
}

fn place_after(text: &str) -> Option<String> {
    let pos = text.find(" place ")?;
    let digits: String = text[pos + " place ".len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

/// Parse one Roblox logcat payload (the CSV after the `Roblox :` tag).
pub fn parse_line(epoch: f64, payload: &str) -> Option<LogEvent> {
    let mut parts = payload.splitn(3, ',');
    let _iso = parts.next()?;
    let elapsed: f64 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next().unwrap_or("");
    // Whatever a game script prints says nothing about the connection.
    if rest.contains("Log::Creator") {
        return None;
    }
    let text = message_of(rest);
    let low = lower(text);
    let tag = lower(&rest[..rest.len() - text.len()]);

    let code_keys = ["disconnect with reason", "disconnect reason received", "error code"];
    let explicit = [
        "lost connection",
        "connection lost",
        "disconnected from",
        "kicked",
        "disconnection notification",
        "connection attempt failed",
        "failed to connect to the",
    ];
    let has_explicit = explicit.iter().any(|p| low.contains(p));
    let has_code = code_keys.iter().any(|k| low.contains(k));

    let kind = if low.contains("banned") && (has_explicit || has_code) {
        EventKind::Ban
    } else if low.contains("! joining game") {
        EventKind::Join {
            session: quoted(text).unwrap_or("").to_string(),
            place: place_after(text).unwrap_or_else(|| "0".into()),
        }
    } else if let Some(pos) = text.find("setStage: (stage:") {
        let tail = &text[pos + "setStage: (stage:".len()..];
        let stage = tail.split(')').next().unwrap_or("").to_string();
        EventKind::Stage(stage)
    } else if low.contains("connection accepted from") || low.contains("assigned peer id") {
        EventKind::Connected
    } else if low.contains("server robloxgithash") {
        EventKind::Ready
    } else if low.contains("doteleport")
        || low.contains("finishteleportwithjoinscriptpayload")
        || low.contains("teleported.")
        || low.contains("teleporting to")
        || low.contains("teleportplaceid")
    {
        EventKind::Teleport {
            begins: low.contains("doteleport") || low.contains("teleporting to"),
        }
    } else if low.contains("raiseteleportinitfailedevent")
        || low.contains("teleport failed")
        || low.contains("teleport init failed")
    {
        EventKind::TeleportFail
    } else if low.contains("client:disconnect")
        || low.contains("destroying megareplicator")
        || low.contains("time to disconnect replication data")
    {
        EventKind::Teardown {
            done: low.contains("destroying megareplicator"),
        }
    } else if low.contains("detected application backgrounding")
        || low.contains("nativeappbridgev2leavegame")
        || low.contains("endgameinbackground")
    {
        EventKind::Background
    } else if (has_explicit || has_code) && !OTHER_SERVICES.iter().any(|s| tag.contains(s)) {
        let code = number_after(text, &code_keys);
        let counted = has_explicit
            || code
                .map(|c| matches!(classify_code(c), CodeClass::Kick | CodeClass::JoinError))
                .unwrap_or(false);
        if !counted {
            return None;
        }
        EventKind::Disconnect {
            code,
            text: text.chars().take(80).collect(),
        }
    } else {
        return None;
    };
    Some(LogEvent {
        epoch,
        elapsed,
        kind,
    })
}

fn is_stuck_join(view: &SessionView, now_epoch: f64) -> bool {
    if view.join_epoch > 0.0 {
        return false;
    }
    let Some(ugc) = view.ugc_no_join else {
        return false;
    };
    let quiet = now_epoch - view.last_epoch;
    let last_elapsed = view.join_elapsed.unwrap_or(ugc);
    quiet >= STUCK_JOIN_QUIET_SECS || last_elapsed - ugc >= STUCK_JOIN_PAST_UGC_SECS
}

/// Walk events in log order and resolve the client's state.
pub fn fold(events: &[LogEvent], now_epoch: f64) -> SessionView {
    fold_from(SessionView::default(), events, now_epoch)
}

/// One client's view after a poll. `fresh` means the script had no cursor for
/// this process and sent the log from its start. That restarts the view,
/// except for a client that was just adopted: its log may begin mid-session,
/// so the adopted state stands and only later lines count.
pub fn next_view(
    prev: Option<SessionView>,
    fresh: bool,
    events: &[LogEvent],
    now_epoch: f64,
) -> SessionView {
    let mut prev = prev.unwrap_or_default();
    let adopted = std::mem::take(&mut prev.adopted);
    match (fresh, adopted) {
        (true, true) => prev,
        (true, false) => fold(events, now_epoch),
        (false, _) => fold_from(prev, events, now_epoch),
    }
}

impl SessionView {
    fn drop_at(&mut self, epoch: f64) {
        self.teleporting = false;
        self.join_pending = false;
        self.dropped = true;
        self.doubt = 0.0;
        self.error_epoch = epoch;
        self.state = LogState::Disconnected;
    }

    /// An error line. During a teleport and shortly after it, it only counts
    /// if nothing explains it in time.
    fn error_at(&mut self, epoch: f64, elapsed: f64) {
        let settling = self.by_teleport && self.ready_elapsed.is_some_and(|ready| elapsed - ready <= SETTLE_SECS);
        if self.dropped || !(self.teleporting || settling) {
            self.connecting = false;
            self.drop_at(epoch);
        } else if self.doubt == 0.0 {
            self.doubt = epoch;
        }
    }

    /// The client itself said at `epoch` that it has a server and shows no
    /// error. True if that takes back an error from the log.
    pub fn alive(&mut self, epoch: f64) -> bool {
        let error = if self.doubt > 0.0 { self.doubt } else { self.error_epoch };
        if (self.doubt == 0.0 && self.state != LogState::Disconnected) || epoch < error + 2.0 {
            return false;
        }
        self.doubt = 0.0;
        self.dropped = false;
        self.connecting = false;
        self.teleporting = false;
        self.join_pending = false;
        self.state = LogState::InGame;
        true
    }
}

/// Fold the new events of one poll onto the session state from the last poll.
pub fn fold_from(
    mut view: SessionView,
    events: &[LogEvent],
    now_epoch: f64,
) -> SessionView {
    for ev in events {
        view.last_epoch = ev.epoch;
        let text = match &ev.kind {
            EventKind::Disconnect { text, .. } => text.clone(),
            _ => String::new(),
        };
        match &ev.kind {
            EventKind::Join { session, place } => {
                view.session = session.clone();
                view.place = place.clone();
                view.join_epoch = ev.epoch;
                view.join_elapsed = Some(ev.elapsed);
                view.ready_elapsed = None;
                view.bg_leave = false;
                view.dropped = false;
                view.doubt = 0.0;
                view.connecting = true;
                view.by_teleport = view.teleporting;
                if view.teleporting {
                    view.join_pending = true;
                    view.state = LogState::Teleporting;
                } else {
                    // The join line only starts loading; the client counts as
                    // in game once the server confirms (RobloxGitHash / UGCGame).
                    view.state = LogState::Starting;
                }
            }
            EventKind::Connected => {
                view.doubt = 0.0;
                if std::mem::take(&mut view.connecting) && view.dropped {
                    // It did answer, only very late.
                    view.dropped = false;
                    view.state = LogState::Starting;
                }
            }
            EventKind::Ready => {
                view.connecting = false;
                view.doubt = 0.0;
                view.bg_leave = false;
                view.dropped = false;
                if view.join_elapsed.is_some() {
                    view.ready_epoch = ev.epoch;
                    view.ready_elapsed = Some(ev.elapsed);
                }
                if view.teleporting {
                    if view.join_pending {
                        view.teleporting = false;
                        view.join_pending = false;
                        view.state = LogState::InGame;
                    } else {
                        view.state = LogState::Teleporting;
                    }
                } else if view.join_epoch > 0.0 {
                    view.state = LogState::InGame;
                }
            }
            EventKind::Stage(stage) => {
                if stage == "UGCGame" {
                    // Server scripts stage; the client is still on the loading
                    // screen until `Server RobloxGitHash` confirms the game.
                    if view.teleporting && view.join_pending {
                        // Arrived, so it was answered.
                        view.connecting = false;
                        view.doubt = 0.0;
                        view.teleporting = false;
                        view.join_pending = false;
                        view.state = LogState::InGame;
                        if view.join_elapsed.is_some() {
                            view.ready_epoch = ev.epoch;
                            view.ready_elapsed = Some(ev.elapsed);
                        }
                    } else if view.join_epoch == 0.0 {
                        if view.ugc_no_join.is_none() {
                            view.ugc_no_join = Some(ev.elapsed);
                        }
                    }
                } else if view.dropped {
                    view.state = LogState::Disconnected;
                } else if view.teleporting || view.join_pending {
                    view.state = LogState::Teleporting;
                } else if view.bg_leave {
                    view.state = LogState::Backgrounded;
                } else if view.join_epoch == 0.0 {
                    view.state = LogState::Starting;
                } else {
                    view.state = LogState::Disconnected;
                }
            }
            // The rest of a teleport that has already failed.
            EventKind::Teleport { begins: false } if view.dropped => {}
            EventKind::Teleport { begins } => {
                if *begins {
                    view.doubt = 0.0;
                }
                view.by_teleport = true;
                view.old_open = true;
                view.connecting = false;
                view.dropped = false;
                view.teleporting = true;
                view.join_pending = false;
                view.join_elapsed = None;
                view.ready_elapsed = None;
                view.ready_epoch = 0.0;
                view.bg_leave = false;
                view.state = LogState::Teleporting;
            }
            EventKind::TeleportFail => view.error_at(ev.epoch, ev.elapsed),
            EventKind::Disconnect { code, .. } => {
                view.last_disconnect = Some(Disconnect {
                    epoch: ev.epoch,
                    code: *code,
                    text,
                });
                // Also after a backgrounding line: every change of focus
                // writes one, and a client on screen would stay "in game".
                view.error_at(ev.epoch, ev.elapsed);
            }
            EventKind::Ban => {
                view.banned = true;
                view.teleporting = false;
                view.join_pending = false;
                view.state = LogState::Banned;
            }
            EventKind::Background => {
                view.bg_leave = true;
            }
            EventKind::Teardown { done } => {
                let limit = if view.old_open { SETTLE_SECS } else { STALE_TEARDOWN_SECS };
                let stale = view
                    .ready_elapsed
                    .map(|ready| ev.elapsed - ready <= limit)
                    .unwrap_or(false);
                // The old connection is closed once the new one is in use:
                // that was the error.
                if *done && view.old_open && !view.connecting && (view.join_pending || stale) {
                    view.old_open = false;
                    view.doubt = 0.0;
                }
                if view.dropped {
                    view.state = LogState::Disconnected;
                } else if stale && !view.teleporting {
                    // Old connection finished cleaning up after a slow teleport.
                } else if view.teleporting || view.join_pending {
                    view.state = LogState::Teleporting;
                } else if view.bg_leave {
                    view.state = LogState::Backgrounded;
                } else {
                    view.error_epoch = ev.epoch;
                    view.state = LogState::Disconnected;
                }
            }
        }
    }
    if view.doubt > 0.0 && now_epoch - view.doubt >= DOUBT_SECS {
        let at = view.doubt;
        view.drop_at(at);
    }
    if view.connecting && now_epoch - view.join_epoch >= NO_ANSWER_SECS && !view.dropped {
        view.drop_at(now_epoch);
    }
    if view.bg_leave && !view.dropped && view.state == LogState::Disconnected {
        view.state = LogState::Backgrounded;
    }
    if view.state == LogState::InGame && view.join_epoch == 0.0 {
        view.state = LogState::Starting;
    }
    if view.last_epoch == 0.0 {
        view.last_epoch = now_epoch;
    }
    if view.state == LogState::Starting && is_stuck_join(&view, now_epoch) {
        view.state = LogState::Disconnected;
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(epoch: f64, payload: &str) -> LogEvent {
        parse_line(epoch, payload).expect("event")
    }

    // Verbatim payloads from data/logs/free.nokaB__2.749.0.1427_*.log
    const B_STAGE_NATIVE: &str =
        "2026-12-21T18:13:34.110Z,9.110000,43296d50,6 [FLog::SingleSurfaceApp] setStage: (stage:Native)";
    const B_STAGE_UGC: &str =
        "2026-12-21T18:13:49.627Z,24.627378,43296d50,6 [FLog::SingleSurfaceApp] setStage: (stage:UGCGame)";
    const B_JOIN: &str =
        "2026-12-21T18:13:50.941Z,25.941515,43296d50,6 [FLog::Output] ! Joining game '5bc8cee1-ab27-4c3b-894f-1d69b5110af8' place 8304191830 at 10.47.6.80";
    const B_GIT_HASH: &str =
        "2026-12-21T18:14:31.507Z,66.507072,43296d50,6 [FLog::ClientRunInfo] Server RobloxGitHash: a9eee1b1c513425fb8a6740f1bc3a95315a0b55a";
    const B_DO_TELEPORT: &str =
        "2026-12-21T18:16:56.854Z,202.522598,43296d50,6,Info [FLog::UgcExperienceController] UgcExperienceController: doTeleport: url https://assetgame.roblox.com";
    const B_TELEPORTED: &str =
        "2026-12-21T18:16:59.096Z,204.765411,b3fe6d50,6 [FLog::SessionTransitionFSM] Teleported.";
    const B_DISCONNECT_OLD: &str =
        "2026-12-21T18:16:57.734Z,203.402161,43296d50,6,Info [DFLog::NetworkClient] Client:Disconnect";
    const B_DISCONNECT_NEW: &str =
        "2026-12-21T18:17:11.068Z,217.068573,43296d50,6,Info [DFLog::NetworkClient] Client:Disconnect";
    const B_REPLICATOR: &str =
        "2026-12-21T18:17:11.501Z,217.501755,43091d50,7 [DFLog::MegaReplicatorLogDisconnectCleanUpLog] Destroying MegaReplicator.";
    const B_NOISE: &str =
        "2026-12-21T18:13:59.281Z,25.281662,43296d50,6,Warning [FLog::CreatorWarning] Warning: [Roblox][CorePackages.LuauForgeChunks.bundled] HTTP error code:`nil`";
    const B_ASSET: &str =
        "2026-12-21T18:14:56.877Z,82.877884,3739d50,6,Error [DFLog::AssetProvider] AssetResolutionWorkflow to get assetid: https://assetdelivery.roblox.com/v1/asset?id=5957972787&serverplaceid=8304191830";

    #[test]
    fn adopted_view_survives_a_cursorless_poll() {
        let seeded = SessionView {
            state: LogState::InGame,
            join_epoch: 100.0,
            ready_epoch: 100.0,
            adopted: true,
            ..Default::default()
        };
        // The log starts after the teleport: only the old server's teardown.
        let cut = vec![ev(1.0, B_DISCONNECT_NEW), ev(2.0, B_REPLICATOR)];
        assert_eq!(next_view(None, true, &cut, 3.0).state, LogState::Disconnected);
        let v = next_view(Some(seeded), true, &cut, 3.0);
        assert_eq!(v.state, LogState::InGame);
        assert!(!v.adopted, "only the first poll is excused");
        // From then on the client is watched like any other.
        let kick = vec![ev(9.0, "2026-12-21T18:20:00.000Z,400.0,1,6 [FLog::Network] Lost connection")];
        assert_eq!(next_view(Some(v), false, &kick, 9.0).state, LogState::Disconnected);
    }

    #[test]
    fn cold_start_ugc_before_join() {
        let events = vec![
            ev(1.0, B_STAGE_NATIVE),
            ev(2.0, B_STAGE_UGC),
            ev(3.0, B_JOIN),
            ev(4.0, B_GIT_HASH),
        ];
        let v = fold(&events, 5.0);
        assert_eq!(v.state, LogState::InGame);
        assert_eq!(v.place, "8304191830");
        assert_eq!(v.session, "5bc8cee1-ab27-4c3b-894f-1d69b5110af8");
        assert_eq!(v.join_epoch, 3.0);
        assert_eq!(v.ready_epoch, 4.0);
    }

    #[test]
    fn cold_start_join_before_ugc() {
        // nokaA 2026-12-21 18:37:53 session: join line arrives before UGCGame.
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_STAGE_UGC),
            ev(3.0, B_GIT_HASH),
        ];
        let v = fold(&events, 4.0);
        assert_eq!(v.state, LogState::InGame);
        assert_eq!(v.place, "8304191830");
        assert_eq!(v.ready_epoch, 3.0);
    }

    #[test]
    fn ugc_stage_before_git_hash_stays_starting() {
        let events = vec![ev(1.0, B_STAGE_UGC), ev(2.0, B_JOIN)];
        assert_eq!(fold(&events, 3.0).state, LogState::Starting);
        let loaded = vec![ev(1.0, B_JOIN), ev(2.0, B_STAGE_UGC)];
        assert_eq!(fold(&loaded, 3.0).state, LogState::Starting);
        let mut ready = loaded;
        ready.push(ev(4.0, B_GIT_HASH));
        assert_eq!(fold(&ready, 5.0).state, LogState::InGame);
    }

    #[test]
    fn join_line_alone_is_not_in_game_yet() {
        let joining = vec![ev(1.0, B_JOIN)];
        assert_eq!(fold(&joining, 2.0).state, LogState::Starting);
        let loaded = vec![ev(1.0, B_JOIN), ev(2.0, B_GIT_HASH)];
        assert_eq!(fold(&loaded, 3.0).state, LogState::InGame);
    }

    #[test]
    fn teleport_teardown_before_ready_stays_teleporting() {
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(10.0, B_DO_TELEPORT),
            ev(11.0, B_DISCONNECT_OLD),
            ev(12.0, B_TELEPORTED),
            ev(13.0, B_JOIN),
            ev(14.0, B_DISCONNECT_NEW),
            ev(15.0, B_REPLICATOR),
            ev(20.0, B_GIT_HASH),
        ];
        let v = fold(&events, 21.0);
        assert_eq!(v.state, LogState::InGame);
        assert!(!v.teleporting);
        assert_eq!(v.ready_epoch, 20.0);
    }

    #[test]
    fn mid_teleport_is_teleporting_not_offline() {
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(10.0, B_DO_TELEPORT),
            ev(11.0, B_DISCONNECT_OLD),
            ev(12.0, B_TELEPORTED),
            ev(13.0, B_JOIN),
            ev(14.0, B_DISCONNECT_NEW),
        ];
        let v = fold(&events, 15.0);
        assert_eq!(v.state, LogState::Teleporting);
    }

    #[test]
    fn slow_teleport_ready_57s_after_join() {
        let mut events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(10.0, B_DO_TELEPORT),
            ev(13.0, B_TELEPORTED),
            ev(14.0, B_JOIN),
            ev(16.0, B_DISCONNECT_NEW),
            ev(17.0, B_REPLICATOR),
        ];
        // Ready arrives 57 s after the join; still fine before a timeout.
        events.push(ev(85.0, B_GIT_HASH));
        let v = fold(&events, 86.0);
        assert_eq!(v.state, LogState::InGame);
        assert_eq!(v.place, "8304191830");
    }

    fn line(elapsed: f64, tag: &str, msg: &str) -> String {
        format!("2026-12-21T18:00:00.000Z,{elapsed:.3},t,6 [FLog::{tag}] {msg}")
    }

    #[test]
    fn stale_teardown_after_ready_is_ignored() {
        let events = vec![
            ev(1.0, &line(1.0, "Output", "! Joining game 'a' place 1 at 1.1.1.1")),
            ev(2.0, &line(2.0, "ClientRunInfo", "Server RobloxGitHash: x")),
            ev(10.0, &line(10.0, "UgcExperienceController", "UgcExperienceController: doTeleport: url x")),
            ev(11.0, &line(11.0, "SessionTransitionFSM", "Teleported.")),
            ev(12.0, &line(12.0, "Output", "! Joining game 'b' place 2 at 1.1.1.1")),
            ev(20.0, &line(20.0, "ClientRunInfo", "Server RobloxGitHash: y")),
            ev(23.0, &line(23.0, "NetworkClient", "Client:Disconnect")),
            ev(24.0, &line(24.0, "MegaReplicatorLogDisconnectCleanUpLog", "Destroying MegaReplicator.")),
        ];
        let v = fold(&events, 25.0);
        assert_eq!(v.state, LogState::InGame);
    }

    #[test]
    fn late_teardown_counts_as_disconnect() {
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(30.0, B_DISCONNECT_NEW),
        ];
        let v = fold(&events, 31.0);
        assert_eq!(v.state, LogState::Disconnected);
    }

    #[test]
    fn noise_lines_produce_no_event() {
        assert!(parse_line(1.0, B_NOISE).is_none());
        assert!(parse_line(1.0, B_ASSET).is_none());
    }

    #[test]
    fn code_classes_match_looni_rules() {
        assert_eq!(classify_code(0), CodeClass::Clean);
        assert_eq!(classify_code(267), CodeClass::Kick);
        assert_eq!(classify_code(277), CodeClass::Kick);
        assert_eq!(classify_code(404), CodeClass::Transport);
        assert_eq!(classify_code(503), CodeClass::Server);
        assert_eq!(classify_code(529), CodeClass::JoinError);
    }

    #[test]
    fn http_error_codes_are_ignored_but_kicks_count() {
        assert!(parse_line(
            1.0,
            "2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::Output] HTTP request failed, Error Code: 404"
        )
        .is_none());
        assert!(parse_line(
            1.0,
            "2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::Output] HTTP request failed, Error Code: 503"
        )
        .is_none());
        let kick = parse_line(
            1.0,
            "2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::Output] Sending disconnect with reason: 277",
        );
        assert!(matches!(
            kick.map(|e| e.kind),
            Some(EventKind::Disconnect { code: Some(277), .. })
        ));
        let join_err = parse_line(
            1.0,
            "2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::Output] Sending disconnect with reason: 0",
        );
        assert!(join_err.is_none());
        let err529 = parse_line(
            1.0,
            "2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::Output] Error Code: 529",
        );
        assert!(matches!(
            err529.map(|e| e.kind),
            Some(EventKind::Disconnect { code: Some(529), .. })
        ));
        let kicked = parse_line(
            1.0,
            "2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::Output] You were kicked from this experience: AFK (Error Code: 267)",
        );
        assert!(matches!(
            kicked.map(|e| e.kind),
            Some(EventKind::Disconnect { code: Some(267), .. })
        ));
    }

    #[test]
    fn banned_line_is_terminal() {
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(
                3.0,
                "2026-12-21T18:00:00.000Z,3.0,t,6 [FLog::Output] You have been permanently banned from this experience (Error Code: 267)",
            ),
        ];
        let v = fold(&events, 4.0);
        assert_eq!(v.state, LogState::Banned);
        assert!(v.banned);
    }

    #[test]
    fn teleport_failure_ends_handshake() {
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(10.0, B_DO_TELEPORT),
            ev(11.0, B_TELEPORTED),
            ev(
                12.0,
                "2026-12-21T18:00:00.000Z,12.0,t,6 [FLog::Output] raiseTeleportInitFailedEvent",
            ),
        ];
        assert_eq!(fold(&events, 13.0).state, LogState::Teleporting, "the game may try again");
        let v = fold(&events, 32.0);
        assert_eq!(v.state, LogState::Disconnected);
        assert!(!v.teleporting);
    }

    #[test]
    fn an_error_during_a_teleport_is_a_disconnect() {
        for error in [
            "[FLog::Network] Sending disconnect with reason: 267",
            "[FLog::Network] Disconnect reason received: 277",
            "[FLog::Network] Lost connection with reason : Lost connection to the game server",
            "[FLog::Network] Disconnection Notification. Reason: 1",
            "[FLog::Output] Failed to connect to the Game. (ID = 17: Connection attempt failed)",
            "[FLog::Output] Teleport Failed (Error Code: 773)",
            "[FLog::Output] raiseTeleportInitFailedEvent",
        ] {
            let mut events = vec![
                ev(1.0, B_JOIN),
                ev(2.0, B_GIT_HASH),
                // Written at every change of focus; the client is still on screen.
                ev(5.0, "2026-12-21T18:00:00.000Z,5.0,t,6 [FLog::Output] Detected application backgrounding"),
                ev(10.0, B_DO_TELEPORT),
                ev(11.0, "2026-12-21T18:00:00.000Z,11.0,t,6 [FLog::Output] Detected application backgrounding"),
                ev(12.0, &format!("2026-12-21T18:00:00.000Z,12.0,t,6 {error}")),
            ];
            assert_eq!(fold(&events, 13.0).state, LogState::Teleporting, "{error}");
            assert_eq!(fold(&events, 32.0).state, LogState::Disconnected, "{error}");
            // What the old teleport still writes does not bring it back.
            events.extend([ev(13.0, B_DISCONNECT_OLD), ev(14.0, B_TELEPORTED), ev(15.0, B_REPLICATOR), ev(16.0, B_STAGE_NATIVE)]);
            assert_eq!(fold(&events, 32.0).state, LogState::Disconnected, "{error}");
            // A real new teleport or join does.
            events.push(ev(20.0, B_DO_TELEPORT));
            assert_eq!(fold(&events, 21.0).state, LogState::Teleporting, "{error}");
            events.extend([ev(22.0, B_JOIN), ev(23.0, B_GIT_HASH)]);
            assert_eq!(fold(&events, 24.0).state, LogState::InGame, "{error}");
        }
    }

    /// "Connection Failed, no response from server (279)" during a teleport.
    #[test]
    fn a_join_without_an_answer_is_a_disconnect() {
        const ACCEPTED: &str = "2026-12-21T18:13:52.0Z,27.6,t,6 [DFLog::NetworkClient] Connection accepted from 128.116.33.33|65395";
        let before = [ev(1.0, B_JOIN), ev(2.0, ACCEPTED), ev(9.0, B_GIT_HASH), ev(100.0, B_DO_TELEPORT), ev(103.0, B_TELEPORTED), ev(104.0, B_JOIN)];
        let v = fold(&before, 110.0);
        assert_eq!(v.state, LogState::Teleporting);
        // Nothing new in the log; the old connection still cleans up.
        let v = next_view(Some(v), false, &[ev(112.0, B_REPLICATOR)], 112.0);
        assert_eq!(v.state, LogState::Teleporting);
        let v = next_view(Some(v), false, &[], 125.0);
        assert_eq!(v.state, LogState::Disconnected);
        // A very late answer still counts.
        let late = next_view(Some(v), false, &[ev(126.0, ACCEPTED)], 126.0);
        assert_eq!(late.state, LogState::Starting);
        assert_eq!(next_view(Some(late), false, &[ev(140.0, B_GIT_HASH)], 200.0).state, LogState::InGame);
        // Answered in time: loading may take as long as it takes.
        let v = next_view(Some(fold(&before, 105.0)), false, &[ev(105.0, ACCEPTED)], 105.0);
        assert_eq!(next_view(Some(v), false, &[], 190.0).state, LogState::Teleporting);
        // The same for a first join.
        assert_eq!(fold(&[ev(1.0, B_JOIN)], 22.0).state, LogState::Disconnected);
        assert_eq!(fold(&[ev(1.0, B_JOIN), ev(2.0, ACCEPTED)], 90.0).state, LogState::Starting);
    }

    const ACCEPTED: &str = "2026-12-21T18:13:52.0Z,27.6,t,6 [DFLog::NetworkClient] Connection accepted from 128.116.33.33|65395";
    const LOST: &str = "2026-12-21T18:13:52.0Z,28.0,t,6 [FLog::Network] Disconnect reason received: 277";

    /// The line as if Roblox wrote it at `t` on its own clock as well.
    fn at(t: f64, payload: &str) -> LogEvent {
        LogEvent { elapsed: t, ..ev(t, payload) }
    }

    /// The old server's connection ends while the new one is already in use.
    #[test]
    fn an_error_of_the_old_server_is_not_a_disconnect() {
        let teleport = [at(1.0, B_JOIN), at(2.0, ACCEPTED), at(9.0, B_GIT_HASH), at(100.0, B_DO_TELEPORT), at(102.0, LOST)];
        let mut v = next_view(None, true, &teleport, 103.0);
        for (now, line) in [(110.0, B_TELEPORTED), (110.1, B_JOIN), (111.0, ACCEPTED), (113.0, LOST), (113.1, B_DISCONNECT_NEW), (114.0, B_REPLICATOR)] {
            assert_eq!(v.state, LogState::Teleporting, "before {line}");
            v = next_view(Some(v), false, &[at(now, line)], now);
        }
        // Loading takes as long as it takes.
        v = next_view(Some(v), false, &[], 150.0);
        assert_eq!(v.state, LogState::Teleporting);
        v = next_view(Some(v), false, &[at(156.0, B_GIT_HASH)], 156.0);
        assert_eq!(v.state, LogState::InGame);
    }

    #[test]
    fn an_old_server_that_ends_after_the_arrival_is_not_a_disconnect() {
        let events = [at(1.0, B_JOIN), at(2.0, ACCEPTED), at(9.0, B_GIT_HASH), at(100.0, B_DO_TELEPORT), at(103.0, B_TELEPORTED), at(103.1, B_JOIN), at(104.0, ACCEPTED), at(108.0, B_GIT_HASH)];
        let v = fold(&events, 108.0);
        let v = next_view(Some(v), false, &[at(121.0, LOST)], 121.0);
        assert_eq!(v.state, LogState::InGame);
        let v = next_view(Some(v), false, &[at(122.0, B_DISCONNECT_NEW), at(123.0, B_REPLICATOR)], 123.0);
        assert_eq!(next_view(Some(v.clone()), false, &[], 200.0).state, LogState::InGame);
        // The old one is gone, so this is the client's own connection.
        let v = next_view(Some(v), false, &[at(200.0, LOST)], 200.0);
        assert_eq!(v.state, LogState::Disconnected);
    }

    /// Arrived without the line that says so: the 20 s wait for an answer is over.
    #[test]
    fn a_client_that_arrived_no_longer_waits_for_an_answer() {
        let events = [at(1.0, B_JOIN), at(2.0, B_GIT_HASH), at(100.0, B_DO_TELEPORT), at(103.0, B_TELEPORTED), at(104.0, B_JOIN), at(106.0, B_STAGE_UGC)];
        assert_eq!(fold(&events, 107.0).state, LogState::InGame);
        assert_eq!(fold(&events, 130.0).state, LogState::InGame);
    }

    #[test]
    fn the_client_itself_can_take_back_an_error() {
        let mut v = fold(&[at(1.0, B_JOIN), at(2.0, ACCEPTED), at(9.0, B_GIT_HASH), at(200.0, LOST)], 200.0);
        assert_eq!(v.state, LogState::Disconnected);
        assert!(!v.alive(201.0), "the error window may still be on its way");
        assert!(v.alive(202.0));
        assert_eq!(next_view(Some(v.clone()), false, &[], 260.0).state, LogState::InGame);
        assert!(!v.alive(261.0), "nothing to take back");
        // The next one counts again.
        assert_eq!(next_view(Some(v), false, &[at(300.0, LOST)], 300.0).state, LogState::Disconnected);
    }

    /// Kicked after arriving, with no word from the client itself.
    #[test]
    fn a_kick_right_after_a_teleport_still_counts() {
        let arrived = [at(1.0, B_JOIN), at(2.0, B_GIT_HASH), at(100.0, B_DO_TELEPORT), at(103.1, B_JOIN), at(104.0, ACCEPTED), at(105.0, B_REPLICATOR), at(108.0, B_GIT_HASH)];
        let v = next_view(Some(fold(&arrived, 108.0)), false, &[at(112.0, LOST), at(112.1, B_REPLICATOR)], 113.0);
        assert_eq!(v.state, LogState::InGame);
        assert_eq!(next_view(Some(v), false, &[], 132.0).state, LogState::Disconnected);
    }

    #[test]
    fn errors_of_other_services_are_ignored() {
        for tag in ["DFLog::WebSocketTraceError", "DFLog::HttpTraceError", "DFLog::AssetProvider", "FLog::Audio", "FLog::VoiceChat"] {
            let line = format!("2026-12-21T18:00:00.000Z,1.0,t,6,Error [{tag}] Lost connection, failed to connect to the host");
            assert!(parse_line(1.0, &line).is_none(), "{tag}");
        }
    }

    #[test]
    fn what_scripts_print_is_ignored() {
        for text in ["Teleporting to a new server", "x was kicked", "Lost connection", "You are banned, Error Code: 267"] {
            let line = format!("2026-12-21T18:00:00.000Z,1.0,t,6 [FLog::CreatorOutput] {text}");
            assert!(parse_line(1.0, &line).is_none(), "{text}");
        }
    }

    #[test]
    fn backgrounding_markers_are_not_a_drop() {
        let events = vec![
            ev(1.0, B_JOIN),
            ev(2.0, B_GIT_HASH),
            ev(
                3.0,
                "2026-12-21T18:00:00.000Z,3.0,t,6 [FLog::Output] Detected application backgrounding",
            ),
            ev(4.0, B_STAGE_NATIVE),
        ];
        let v = fold(&events, 5.0);
        assert_eq!(v.state, LogState::Backgrounded);
    }

    #[test]
    fn stuck_join_error_goes_disconnected_when_quiet() {
        let events = vec![ev(1.0, B_STAGE_UGC)];
        assert_eq!(fold(&events, 5.0).state, LogState::Starting);
        assert_eq!(fold(&events, 25.0).state, LogState::Disconnected);
    }
}
