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
    /// The server just joined answers. The one left behind never logs this again.
    Answered,
    /// Roblox gave up reaching the server just joined and shows error 279.
    /// `sure`: in the words only Roblox's own connection uses.
    ConnectFailed { sure: bool },
    /// The server closed the connection and Roblox shows error 256. Without a code
    /// and without the lines a connection otherwise ends with (`Teardown`).
    Dropped,
    /// Roblox's own error state, in which it shows its error window. 17 times in 62
    /// logs, always while joining, and no client ever came back from it.
    ErrorShown,
    /// Any teleport handshake marker (doTeleport, ...).
    Teleport,
    /// `Teleported.`: the old server is left for good.
    Teleported,
    /// A connection goes away: this one, or the old server's after a teleport.
    Teardown(Teardown),
    /// Explicit connection failure or a counted disconnect code.
    Disconnect { code: Option<u32>, text: String },
    /// Permanently banned from the experience.
    Ban,
    /// App sent to the background (not a drop).
    Background,
    /// Teleport could not start or could not complete.
    TeleportFail,
}

/// Seen in every log of 2026-12: leaving a server logs `Client:Disconnect` and
/// `Time to disconnect replication data`. Seconds later, for a teleport after the
/// new server's join line, its remains log `Client:Disconnect` again and
/// `Destroying MegaReplicator`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Teardown {
    /// `Time to disconnect replication data`: the connection in use ended.
    Live,
    /// `Client:Disconnect`: either of the two.
    Client,
    /// `Destroying MegaReplicator`: the remains are gone.
    Gone,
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
    /// Roblox closed the game (267 kicked, 277 connection lost, ...).
    Kick,
    /// The client left by itself, as in every teleport (285).
    Left,
    /// HTTP 4xx noise (asset/API failures).
    Transport,
    /// HTTP 500-509 server noise (one failed request).
    Server,
    /// Join failure (e.g. 529).
    JoinError,
    /// Anything else: not a disconnect signal.
    Other,
}

/// Numbers from Roblox's own list, `Enum.ConnectionError`. 769-775 (a teleport
/// that did not work) are `Other`: the player stays in the server they are in.
pub fn classify_code(code: u32) -> CodeClass {
    if code == 0 {
        CodeClass::Clean
    } else if matches!(code, 276 | 285 | 301) {
        CodeClass::Left
    } else if (256..=314).contains(&code) {
        CodeClass::Kick
    } else if (400..500).contains(&code) {
        CodeClass::Transport
    } else if (500..512).contains(&code) {
        CodeClass::Server
    } else if (512..=611).contains(&code) {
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
    /// Newest counted disconnect seen in this scan (one-shot events).
    pub last_disconnect: Option<Disconnect>,
    /// Epoch of the newest log line folded so far (quiet-log clock).
    pub last_epoch: f64,
    /// Set by the resume pass, not read from the log; cleared by the next poll.
    pub adopted: bool,
    /// The old server's remains are not gone yet after a teleport.
    pub cleanup_due: u8,
    /// The old connection was closed for the running teleport.
    pub left_old: bool,
    /// Joined, but the server has not answered yet.
    pub answer_due: bool,
    /// Old connections, left by teleports, whose `Time to disconnect` line is still due.
    pub closing_due: u8,
    /// When the running teleport's old server was left, 0 before that.
    pub left_epoch: f64,
    /// This client logs answers, so a missing one means something.
    pub answers_known: bool,
    /// Ready marker of the game a running teleport started from.
    pub came_from: Option<(f64, Option<f64>)>,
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
/// How long after the ready marker the old server's connection may still end.
const CLEANUP_SECS: f64 = 300.0;
/// Only for a log that says nothing. Roblox tries again after 11 to 48 s without an
/// answer and gives up another 20 to 39 s later; a client that is still trying must
/// not be restarted (it was with 30 s here, in 0.12.3).
const NO_ANSWER_SECS: f64 = 120.0;
/// The next join line comes within 21 s of leaving the old server, on the slowest
/// phone seen. After this long there is none coming.
const NO_JOIN_SECS: f64 = 90.0;
/// A join that reaches UGCGame without a join line and stays quiet this long
/// is a failed join (529 / expired session) rather than a slow load.
const STUCK_JOIN_QUIET_SECS: f64 = 20.0;
const STUCK_JOIN_PAST_UGC_SECS: f64 = 15.0;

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

    let code_keys: [&str; 2] = ["disconnect with reason", "error code"];
    // Other parts of Roblox lose connections and mention kicks too.
    let network = rest.contains("Log::Network]") || low.contains("server") || low.contains("from game");
    let has_explicit = low.contains("disconnection notification")
        || network && ["lost connection", "connection lost", "disconnected from"].iter().any(|p| low.contains(p))
        || ["you were kicked", "you have been kicked", "you've been kicked"].iter().any(|p| low.contains(p));
    let has_code = code_keys.iter().any(|k| low.contains(k)) && !low.contains("http");

    let kind = if low.contains("banned") && (has_explicit || has_code) {
        EventKind::Ban
    } else if low.contains("client has been disconnected with reason") {
        EventKind::Dropped
    } else if low.contains("session transition fsm: error occurred") {
        EventKind::ErrorShown
    } else if low.contains("! joining game") {
        EventKind::Join {
            session: quoted(text).unwrap_or("").to_string(),
            place: place_after(text).unwrap_or_else(|| "0".into()),
        }
    } else if let Some(pos) = text.find("setStage: (stage:") {
        let tail = &text[pos + "setStage: (stage:".len()..];
        let stage = tail.split(')').next().unwrap_or("").to_string();
        EventKind::Stage(stage)
    } else if low.contains("connection accepted from") || low.contains("assigned peer id") || low.contains("handshake complete") {
        EventKind::Answered
    } else if low.contains("server robloxgithash") {
        EventKind::Ready
    } else if low.contains("teleported.") {
        EventKind::Teleported
    } else if low.contains("doteleport")
        || low.contains("finishteleportwithjoinscriptpayload")
        || low.contains("teleporting to")
        || low.contains("teleportplaceid")
    {
        EventKind::Teleport
    } else if low.contains("raiseteleportinitfailedevent")
        || low.contains("teleport failed")
        || low.contains("teleport init failed")
    {
        EventKind::TeleportFail
    } else if low.contains("time to disconnect replication data") {
        EventKind::Teardown(Teardown::Live)
    } else if low.contains("destroying megareplicator") {
        EventKind::Teardown(Teardown::Gone)
    } else if low.contains("client:disconnect") || rest.contains("Log::RbxTransport") && low.contains("disconnected from") {
        EventKind::Teardown(Teardown::Client)
    } else if low.contains("detected application backgrounding")
        || low.contains("nativeappbridgev2leavegame")
        || low.contains("endgameinbackground")
    {
        EventKind::Background
    } else if has_explicit || has_code {
        let code = number_after(text, &code_keys);
        let counted = match code.filter(|_| has_code) {
            Some(c) => matches!(classify_code(c), CodeClass::Kick | CodeClass::JoinError),
            None => has_explicit,
        };
        if !counted {
            return None;
        }
        EventKind::Disconnect {
            code,
            text: text.chars().take(80).collect(),
        }
    } else if low.contains("connection attempt failed") || low.contains("failed to connect to server") {
        EventKind::ConnectFailed { sure: low.contains("failed to connect to server") }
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

/// Whether a closing connection can be the server left by the last teleport.
fn old_remains(view: &SessionView, ev: &LogEvent) -> bool {
    view.cleanup_due > 0 && view.ready_elapsed.is_some_and(|ready| ev.elapsed - ready <= CLEANUP_SECS)
}

/// The server just joined can't be reached.
fn unreachable(view: &mut SessionView, epoch: f64) {
    lost(view, epoch, 279, "the new server does not answer");
}

/// The running teleport failed. It stays a teleport underneath, so whatever shows
/// that it goes on after all still counts.
fn lost(view: &mut SessionView, epoch: f64, code: u32, why: &str) {
    view.state = LogState::Disconnected;
    view.last_disconnect = Some(Disconnect { epoch, code: Some(code), text: format!("{why} ({code})") });
}

/// The old server is left, seen first at `epoch`.
fn left(view: &mut SessionView, epoch: f64) {
    if view.left_epoch == 0.0 {
        view.left_epoch = epoch;
    }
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
                if view.teleporting {
                    view.cleanup_due = view.cleanup_due.saturating_add(1);
                }
                view.answer_due = true;
                view.session = session.clone();
                view.place = place.clone();
                view.join_epoch = ev.epoch;
                view.join_elapsed = Some(ev.elapsed);
                view.ready_elapsed = None;
                view.bg_leave = false;
                if view.teleporting {
                    view.join_pending = true;
                    view.state = LogState::Teleporting;
                } else {
                    // The join line only starts loading; the client counts as
                    // in game once the server confirms (RobloxGitHash / UGCGame).
                    view.state = LogState::Starting;
                }
            }
            EventKind::Answered => {
                let given_up = view.state == LogState::Disconnected && view.answer_due;
                view.answer_due = false;
                view.answers_known = true;
                // Later than anyone would wait, but it did answer.
                if view.teleporting && view.join_pending {
                    view.state = LogState::Teleporting;
                } else if given_up {
                    view.state = LogState::Starting;
                }
            }
            EventKind::ConnectFailed { sure } => {
                // Also after a handshake: only a loaded game proves the connection.
                if view.answer_due || (*sure && (view.state == LogState::Starting || (view.teleporting && view.join_pending))) {
                    view.answer_due = true;
                    unreachable(&mut view, ev.epoch);
                }
            }
            // An old server may say this too, as long as its connection is open or the
            // new one has not answered. `ErrorShown` follows within a second.
            EventKind::Dropped => {
                let here = match view.state {
                    LogState::Teleporting => view.join_pending,
                    LogState::Starting => view.join_epoch > 0.0,
                    state => state == LogState::InGame,
                };
                if here && !view.answer_due && view.closing_due == 0 {
                    lost(&mut view, ev.epoch, 256, "the server closed the connection");
                }
            }
            // Only while joining: a failed teleport may be an error too, and leaves the
            // player in the game.
            EventKind::ErrorShown => {
                let joining = match view.state {
                    LogState::Teleporting => view.join_pending,
                    LogState::Starting => view.join_epoch > 0.0,
                    _ => false,
                };
                if joining {
                    view.state = LogState::Disconnected;
                    view.last_disconnect = Some(Disconnect { epoch: ev.epoch, code: None, text: "Roblox shows an error window".into() });
                }
            }
            EventKind::Ready => {
                view.bg_leave = false;
                view.answer_due = false;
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
            EventKind::Teleport | EventKind::Teleported => {
                if !view.teleporting || view.join_pending {
                    view.left_epoch = 0.0;
                    // Only a server that answered has a connection to close.
                    if !view.answer_due && view.join_epoch > 0.0 {
                        view.closing_due = view.closing_due.saturating_add(1);
                    }
                }
                if !view.teleporting {
                    view.left_old = false;
                    view.came_from = (view.state == LogState::InGame).then_some((view.ready_epoch, view.ready_elapsed));
                }
                if ev.kind == EventKind::Teleported {
                    view.left_old = true;
                    left(&mut view, ev.epoch);
                }
                view.teleporting = true;
                view.join_pending = false;
                view.answer_due = false;
                view.join_elapsed = None;
                view.ready_elapsed = None;
                view.ready_epoch = 0.0;
                view.bg_leave = false;
                view.state = LogState::Teleporting;
            }
            EventKind::TeleportFail => {
                let before = view.came_from.take().filter(|_| view.teleporting && !view.left_old && !view.join_pending);
                let playing = !view.teleporting && view.state == LogState::InGame;
                view.teleporting = false;
                view.join_pending = false;
                view.state = if view.bg_leave {
                    LogState::Backgrounded
                } else if let Some((epoch, elapsed)) = before {
                    // It never left the server it was in.
                    view.ready_epoch = epoch;
                    view.ready_elapsed = elapsed;
                    LogState::InGame
                } else if playing {
                    LogState::InGame
                } else {
                    LogState::Disconnected
                };
            }
            // The old server's connection ends in every teleport. A new one that
            // really fails has a code, or runs into the teleport's time limit.
            EventKind::Disconnect { code, .. } if view.teleporting && (!view.join_pending || code.is_none()) => {
                if !view.join_pending {
                    left(&mut view, ev.epoch);
                }
            }
            // A server that has not answered can't kick or drop anyone: that is the
            // old one. All it can do is refuse the join.
            EventKind::Disconnect { code: Some(c), .. }
                if view.teleporting && view.answer_due && view.answers_known && *c != 279 && classify_code(*c) != CodeClass::JoinError => {}
            EventKind::Disconnect { code: None, .. } if view.state == LogState::InGame && old_remains(&view, ev) => {}
            EventKind::Disconnect { code, .. } => {
                view.teleporting = false;
                view.join_pending = false;
                view.last_disconnect = Some(Disconnect {
                    epoch: ev.epoch,
                    code: *code,
                    text,
                });
                view.state = if view.bg_leave {
                    LogState::Backgrounded
                } else {
                    LogState::Disconnected
                };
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
            EventKind::Teardown(part) => {
                // Old connections end first. Slow phones log that after the new join,
                // even after the new server's answer.
                let old = *part == Teardown::Live && view.closing_due > 0;
                if old {
                    view.closing_due -= 1;
                }
                // The connection in use never ends without its Live line, so the first
                // line alone is an old server's, however late.
                let remains = match part {
                    Teardown::Client => view.cleanup_due > 0,
                    Teardown::Live => old && old_remains(&view, ev),
                    Teardown::Gone => old_remains(&view, ev),
                };
                // Older servers' remains may still turn up while the current one is in use.
                if view.teleporting && !view.join_pending && (*part == Teardown::Live || view.cleanup_due == 0) {
                    view.left_old = true;
                    left(&mut view, ev.epoch);
                }
                if *part == Teardown::Gone {
                    view.cleanup_due = view.cleanup_due.saturating_sub(1);
                }
                let stale = view
                    .ready_elapsed
                    .map(|ready| ev.elapsed - ready <= STALE_TEARDOWN_SECS)
                    .unwrap_or(false);
                if (stale || remains) && !view.teleporting {
                    // Old connection finished cleaning up after a slow teleport.
                } else if *part == Teardown::Live && !old && view.teleporting && view.join_pending && !view.answer_due {
                    // Only a connection in use logs this, and the old ones already have.
                    lost(&mut view, ev.epoch, 256, "the new server's connection is gone");
                } else if view.teleporting || view.join_pending {
                    // The lines after a lost connection don't bring it back.
                    if view.state != LogState::Disconnected {
                        view.state = LogState::Teleporting;
                    }
                } else if view.bg_leave {
                    view.state = LogState::Backgrounded;
                } else {
                    view.state = LogState::Disconnected;
                }
            }
        }
    }
    if view.state == LogState::Teleporting
        && view.join_pending
        && view.answer_due
        && view.answers_known
        && now_epoch - view.join_epoch >= NO_ANSWER_SECS
    {
        unreachable(&mut view, now_epoch);
    }
    if view.state == LogState::Teleporting && !view.join_pending && view.left_epoch > 0.0 && now_epoch - view.left_epoch >= NO_JOIN_SECS {
        lost(&mut view, now_epoch, 256, "left the old server and joined no other");
    }
    if view.bg_leave && view.state == LogState::Disconnected {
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

    /// Prints each change of state in real logs: `MONKE_LOGS=<folder> cargo test
    /// real_logs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_logs() {
        for f in std::fs::read_dir(std::env::var("MONKE_LOGS").unwrap()).unwrap().flatten() {
            let text = String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).into_owned();
            println!("== {} lines", text.lines().count());
            // Every teleport that worked, cut off where its new server answered.
            let all: Vec<LogEvent> = text.lines().filter_map(|l| parse_line(1.0, l)).map(|e| LogEvent { epoch: e.elapsed, ..e }).collect();
            let (mut leaving, mut cut) = (false, 0);
            for (i, e) in all.iter().enumerate() {
                match e.kind {
                    EventKind::Teleported => leaving = true,
                    EventKind::Answered if leaving => {
                        (leaving, cut) = (false, cut + 1);
                        let join = fold(&all[..i], e.epoch).join_epoch;
                        // What the old server still had to say comes in the meantime.
                        let mut rest = all[..i].to_vec();
                        rest.extend(all[i..].iter().take_while(|e| e.kind != EventKind::Ready).filter(|e| matches!(e.kind, EventKind::Teardown(_) | EventKind::Disconnect { .. })).cloned());
                        assert_eq!(fold(&rest, join + 119.0).state, LogState::Teleporting, "{join}");
                        assert_eq!(fold(&rest, join + 121.0).state, LogState::Disconnected, "{join}");
                        assert_eq!(fold(&all[..=i], join + 170.0).state, LogState::Teleporting, "{join} answered, loads slowly");
                    }
                    _ => {}
                }
                // At every line of a teleport that worked: no error, also not on a slow poll.
                let v = fold(&all[..=i], e.epoch + 14.0);
                assert!(!v.teleporting || v.state == LogState::Teleporting, "{} {:?}", e.epoch, v.state);
            }
            println!("{cut} teleport(s) cut off before the answer");
            let mut view = SessionView::default();
            for l in text.lines() {
                let Some(e) = parse_line(1.0, l) else { continue };
                let epoch = e.elapsed;
                let was = view.state;
                let what = format!("{:?}", e.kind);
                view = fold_from(view, &[LogEvent { epoch, ..e }], epoch);
                if view.state != was {
                    println!("{epoch:>10.1} {:?}  <- {}", view.state, what.split_whitespace().next().unwrap_or(""));
                }
            }
        }
    }

    /// A teleport as in the logs of 2026-12-21, on a phone so slow that the old
    /// server's remains go `late` seconds after the new one is ready.
    fn arrived(late: f64) -> Vec<LogEvent> {
        [
            (1.0, "Output", "! Joining game 'a' place 1 at 1.1.1.1"),
            (2.0, "Output", "Server RobloxGitHash: x"),
            (100.0, "UgcExperienceController", "UgcExperienceController: doTeleport: url x"),
            (100.7, "NetworkClient", "Client:Disconnect"),
            (100.8, "Network", "Sending disconnect with reason: 285"),
            (100.9, "Network", "Time to disconnect replication data: 6.9"),
            (101.0, "Network", "Lost connection with reason : Disconnected"),
            (104.0, "SessionTransitionFSM", "Teleported."),
            (104.1, "Output", "! Joining game 'b' place 2 at 1.1.1.1"),
            (117.0, "Output", "Server RobloxGitHash: x"),
            (117.0 + late, "NetworkClient", "Client:Disconnect"),
            (117.5 + late, "MegaReplicatorLogDisconnectCleanUpLog", "Destroying MegaReplicator."),
        ]
        .iter()
        .filter_map(|(at, tag, msg)| parse_line(*at, &line(*at, tag, msg)))
        .collect()
    }

    #[test]
    fn old_servers_remains_are_not_a_disconnect_however_late() {
        for late in [1.0, 25.0, 90.0] {
            let all = arrived(late);
            for n in 3..=all.len() {
                let state = fold(&all[..n], all[n - 1].epoch + 14.0).state;
                assert!(matches!(state, LogState::Teleporting | LogState::InGame), "{late} s, line {n}: {state:?}");
            }
            assert_eq!(fold(&all, 999.0).state, LogState::InGame);
        }
    }

    #[test]
    fn real_ends_still_count_after_a_teleport() {
        for (tag, msg) in [
            ("NetworkClient", "Client:Disconnect"),
            ("Network", "Time to disconnect replication data: 5.0"),
            ("Network", "Sending disconnect with reason: 277"),
            ("Network", "Lost connection with reason : Lost connection to the game server"),
            ("Output", "You were kicked from this experience: AFK (Error Code: 267)"),
            ("SingleSurfaceApp", "setStage: (stage:LuaApp)"),
        ] {
            let mut all = arrived(25.0);
            all.push(ev(300.0, &line(300.0, tag, msg)));
            assert_eq!(fold(&all, 301.0).state, LogState::Disconnected, "{msg}");
        }
        // With the remains still due, whatever proves that the new connection ended.
        for msg in ["Time to disconnect replication data: 5.0", "Sending disconnect with reason: 277"] {
            let mut all = arrived(25.0);
            all.truncate(all.len() - 2);
            all.push(ev(140.0, &line(140.0, "Network", msg)));
            assert_eq!(fold(&all, 141.0).state, LogState::Disconnected, "{msg}");
        }
    }

    #[test]
    fn a_kick_by_the_new_server_ends_the_teleport() {
        let mut all = arrived(1.0);
        all.truncate(all.len() - 3);
        all.push(ev(110.0, &line(110.0, "Network", "Sending disconnect with reason: 267")));
        assert_eq!(fold(&all, 111.0).state, LogState::Disconnected);
    }

    /// Playing, then a teleport whose new server is joined at 104.1.
    fn joining_the_next(tail: &[(f64, &str, &str)]) -> Vec<LogEvent> {
        let mut all = arrived(1.0);
        all.truncate(all.len() - 3);
        all.insert(1, ev(1.5, &line(1.5, "Network", "Connection accepted from 1.1.1.1|5")));
        all.extend(tail.iter().map(|(at, tag, msg)| ev(*at, &line(*at, tag, msg))));
        all
    }

    /// Error 279 on the screen during a teleport, with nothing about it in the log.
    #[test]
    fn a_new_server_that_never_answers_ends_the_teleport() {
        let all = joining_the_next(&[]);
        assert_eq!(fold(&all, 223.0).state, LogState::Teleporting);
        let lost = fold(&all, 225.0);
        assert_eq!((lost.state, lost.last_disconnect.as_ref().and_then(|d| d.code)), (LogState::Disconnected, Some(279)));
        // Still so on the next poll, until it answers after all or is joined again.
        let lost = next_view(Some(lost), false, &[], 228.0);
        assert_eq!(lost.state, LogState::Disconnected);
        let late = [ev(229.0, &line(229.0, "Network", "Connection accepted from 1.1.1.1|6"))];
        assert_eq!(next_view(Some(lost.clone()), false, &late, 229.0).state, LogState::Teleporting);
        let retry = [ev(229.0, &line(229.0, "Output", "! Joining game 'c' place 2 at 1.1.1.1"))];
        assert_eq!(next_view(Some(lost), false, &retry, 230.0).state, LogState::Teleporting);
    }

    #[test]
    fn an_answered_teleport_may_load_as_long_as_it_takes() {
        for answer in ["Connection accepted from 1.1.1.1|6", "Assigned peer id = 5", "1.1.1.1:6. Handshake complete. scid=ab, dcid=cd"] {
            let all = joining_the_next(&[(105.0, "Network", answer)]);
            assert_eq!(fold(&all, 280.0).state, LogState::Teleporting, "{answer}");
        }
    }

    #[test]
    fn leftover_errors_of_the_old_server_do_not_end_a_teleport() {
        for left in [
            "Sending disconnect with reason: 277", "Sending disconnect with reason: 267", "Lost connection with reason : Lost connection to the game server",
            "Disconnected from server", "Client:Disconnect", "Time to disconnect replication data: 5.0",
        ] {
            let all = joining_the_next(&[(104.5, "Network", left)]);
            assert_eq!(fold(&all, 105.0).state, LogState::Teleporting, "{left}");
            let mut all = joining_the_next(&[(104.5, "Network", left), (105.0, "Network", "Connection accepted from 1.1.1.1|6")]);
            assert_eq!(fold(&all, 170.0).state, LogState::Teleporting, "{left}");
            all.push(ev(171.0, &line(171.0, "Output", "Server RobloxGitHash: x")));
            assert_eq!(fold(&all, 172.0).state, LogState::InGame, "{left}");
        }
    }

    #[test]
    fn a_refused_join_ends_the_teleport_at_once() {
        for said in ["Sending disconnect with reason: 279", "Error Code: 279", "Error Code: 529", "Failed to connect to the Game. (ID = 17: Connection attempt failed)"] {
            assert_eq!(fold(&joining_the_next(&[(110.0, "Network", said)]), 111.0).state, LogState::Disconnected, "{said}");
        }
        // Nothing to do with the server once that has answered.
        let all = joining_the_next(&[(105.0, "Network", "Connection accepted from 1.1.1.1|6"), (106.0, "Output", "Connection attempt failed")]);
        assert_eq!(fold(&all, 107.0).state, LogState::Teleporting);
    }

    /// Error 256 on the screen during a teleport.
    #[test]
    fn losing_the_new_server_ends_the_teleport_and_losing_the_old_one_does_not() {
        let with = |said: &'static str| joining_the_next(&[(105.0, "Network", "Connection accepted from 9.9.9.9|6"), (112.0, "Network", said)]);
        for said in ["Time to disconnect replication data: 6.9", "Sending disconnect with reason: 256"] {
            let mut all = with(said);
            assert_eq!(fold(&all, 113.0).state, LogState::Disconnected, "{said}");
            // What it logs on its way out changes nothing.
            all.push(ev(113.0, &line(113.0, "NetworkClient", "Client:Disconnect")));
            all.push(ev(113.1, &line(113.1, "X", "Destroying MegaReplicator.")));
            assert_eq!(fold(&all, 114.0).state, LogState::Disconnected, "{said}");
        }
        for said in ["Client:Disconnect", "Destroying MegaReplicator.", "Lost connection with reason : Disconnected"] {
            let mut all = with(said);
            assert_eq!(fold(&all, 170.0).state, LogState::Teleporting, "{said}");
            all.push(ev(171.0, &line(171.0, "Output", "Server RobloxGitHash: x")));
            assert_eq!(fold(&all, 172.0).state, LogState::InGame, "{said}");
        }
    }

    /// The lines of a real 256: no code, and none of the usual closing lines.
    #[test]
    fn the_error_window_of_a_teleport_ends_it() {
        const DROPPED: &str = "Client has been disconnected with reason: Disconnected from game, please reconnect";
        const SHOWN: &str = "Session Transition FSM: Error Occurred.";
        let accepted = (105.0, "Network", "Connection accepted from 9.9.9.9|6");
        let gone = (112.0, "Network", DROPPED);
        let shown = (112.3, "Output", SHOWN);
        for lines in [vec![accepted, gone], vec![accepted, gone, shown], vec![accepted, shown], vec![shown]] {
            let mut all = joining_the_next(&lines);
            let view = fold(&all, 113.0);
            assert_eq!((view.state, view.last_disconnect.is_some()), (LogState::Disconnected, true), "{lines:?}");
            // The old server's remains don't bring it back.
            all.push(ev(120.0, &line(120.0, "NetworkClient", "Client:Disconnect")));
            all.push(ev(121.0, &line(121.0, "X", "Destroying MegaReplicator.")));
            assert_eq!(fold(&all, 122.0).state, LogState::Disconnected, "{lines:?}");
            // Loading after all does.
            all.push(ev(130.0, &line(130.0, "Output", "Server RobloxGitHash: x")));
            assert_eq!(fold(&all, 131.0).state, LogState::InGame, "{lines:?}");
        }
        // Before the new server's answer it can only be the old one.
        assert_eq!(fold(&joining_the_next(&[gone]), 113.0).state, LogState::Teleporting);
        // The reason Roblox gave first stays.
        let refused = (111.0, "NetworkClient", "Failed to connect to server after falling back from RbxTransport to RakNet.");
        let view = fold(&joining_the_next(&[refused, shown]), 113.0);
        assert_eq!(view.last_disconnect.and_then(|d| d.code), Some(279));
        // In the game: the drop counts, a mere error (a failed teleport?) does not.
        let playing = |said| {
            let mut all = joining_the_next(&[accepted]);
            all.push(ev(130.0, &line(130.0, "Output", "Server RobloxGitHash: x")));
            all.push(ev(200.0, &line(200.0, "Network", said)));
            fold(&all, 201.0).state
        };
        assert_eq!(playing(DROPPED), LogState::Disconnected);
        assert_eq!(playing(SHOWN), LogState::InGame);
        // What a script prints is no proof.
        assert!(parse_line(1.0, &line(1.0, "CreatorOutput", SHOWN)).is_none());
    }

    /// Times of a real teleport on 2026-12-29, back to the server it came from.
    #[test]
    fn the_old_connection_may_end_after_the_new_server_answered() {
        let all: Vec<LogEvent> = [
            (18.3, "! Joining game 'a' place 1 at 1.1.1.1"),
            (19.5, "Connection accepted from 9.9.9.9|6"),
            (30.5, "Server RobloxGitHash: x"),
            (390.9, "UgcExperienceController: doTeleport: url x"),
            (417.1, "Teleported."),
            (417.2, "! Joining game 'a' place 1 at 1.1.1.1"),
            (419.9, "Connection accepted from 9.9.9.9|6"),
            (420.4, "Client:Disconnect"),
            (422.9, "Time to disconnect replication data: 925.1"),
            (445.3, "Server RobloxGitHash: x"),
            (616.0, "Client:Disconnect"),
            (620.0, "Destroying MegaReplicator."),
        ]
        .iter()
        .map(|(at, msg)| ev(*at, &line(*at, "Network", msg)))
        .collect();
        for n in 4..=all.len() {
            let state = fold(&all[..n], all[n - 1].epoch + 5.0).state;
            assert_eq!(state, if n < 10 { LogState::Teleporting } else { LogState::InGame }, "line {n}");
        }
        // The next one of these is the connection in use.
        let end = [ev(700.0, &line(700.0, "Network", "Time to disconnect replication data: 2.0"))];
        assert_eq!(fold_from(fold(&all, 621.0), &end, 701.0).state, LogState::Disconnected);
    }

    /// The lines of a real 279, cut off as the phone sends them.
    #[test]
    fn a_server_that_can_not_be_reached_is_given_up_when_roblox_does() {
        let retry = (118.0, "NetworkClient", "RbxTransport connection closed, falling back to RakNet. Reason: NoResponse: 1 (No Response)");
        let over = (138.0, "NetworkClient", "Failed to connect to server after falling back from RbxTransport to RakNet. Disconnect co");
        let old = (120.0, "Network", "Time to disconnect replication data: 1113.2");
        // Trying a second way is no failure yet (0.12.3 restarted two clients there).
        assert!(parse_line(118.0, &line(118.0, retry.1, retry.2)).is_none());
        let all = joining_the_next(&[old]);
        assert_eq!(fold(&all, 150.0).state, LogState::Teleporting);
        let gone = fold(&joining_the_next(&[old, over]), 138.0);
        assert_eq!((gone.state, gone.last_disconnect.and_then(|d| d.code)), (LogState::Disconnected, Some(279)));
        let answer = (121.0, "NetworkClient", "Connection accepted from 9.9.9.9|6");
        assert_eq!(fold(&joining_the_next(&[answer]), 160.0).state, LogState::Teleporting);
        let hands = (104.3, "RbxTransportRnaExpConnection", "9.9.9.9:6. Handshake complete. scid=ab, dcid=cd");
        assert_eq!(fold(&joining_the_next(&[hands]), 137.0).state, LogState::Teleporting);
        assert_eq!(fold(&joining_the_next(&[hands, over]), 138.0).state, LogState::Disconnected);
        // The same for a client that was just opened.
        let first: Vec<LogEvent> = [(1.0, "Output", "! Joining game 'a' place 1 at 1.1.1.1"), (20.0, over.1, over.2)]
            .iter()
            .map(|(at, tag, msg)| ev(*at, &line(*at, tag, msg)))
            .collect();
        assert_eq!(fold(&first[..1], 100.0).state, LogState::Starting);
        assert_eq!(fold(&first, 21.0).state, LogState::Disconnected);
        let late = [ev(32.0, &line(32.0, answer.1, answer.2))];
        assert_eq!(fold_from(fold(&first, 31.0), &late, 33.0).state, LogState::Starting);
    }

    #[test]
    fn a_teleport_that_leaves_but_never_joins_ends() {
        let mut all = arrived(1.0);
        let start = all[..3].to_vec();
        all.truncate(all.len() - 4);
        assert_eq!(fold(&all, 185.0).state, LogState::Teleporting);
        assert_eq!(fold(&all, 191.0).state, LogState::Disconnected);
        // It may still go on.
        let join = [ev(192.0, &line(192.0, "Output", "! Joining game 'b' place 2 at 1.1.1.1"))];
        assert_eq!(next_view(Some(fold(&all, 191.0)), false, &join, 192.0).state, LogState::Teleporting);
        // Not left yet: the old server may take its time.
        assert_eq!(fold(&start, 270.0).state, LogState::Teleporting);
    }

    /// Should Roblox rename the line, only the teleport's own time limit is left.
    #[test]
    fn a_client_that_never_logs_answers_is_not_judged_by_them() {
        let mut all = arrived(1.0);
        all.truncate(all.len() - 3);
        assert_eq!(fold(&all, 280.0).state, LogState::Teleporting);
    }

    #[test]
    fn a_teleport_that_never_starts_leaves_the_player_in_game() {
        let mut all = arrived(1.0);
        all.truncate(3);
        all.push(ev(101.0, &line(101.0, "Output", "raiseTeleportInitFailedEvent: Teleport failed because GameFull (x)")));
        let v = fold(&all, 102.0);
        assert_eq!((v.state, v.ready_epoch), (LogState::InGame, 2.0));
        // Two lines for one failure.
        all.push(ev(101.5, &line(101.5, "Output", "Teleport Failed (Error Code: 773)")));
        assert_eq!(fold(&all, 102.0).state, LogState::InGame);
    }

    #[test]
    fn other_parts_of_roblox_are_not_the_game_connection() {
        for (tag, msg) in [
            ("Voice", "WS connection lost mid-upload"),
            ("Output", "SomeFriend was kicked"),
            ("Output", "HTTP request failed, Error Code: 267"),
            ("Output", "Error Code: 200"),
            ("Network", "Sending disconnect with reason: 285"),
        ] {
            assert!(parse_line(1.0, &line(1.0, tag, msg)).is_none(), "{msg}");
        }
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
    fn code_classes_follow_roblox_list() {
        assert_eq!(classify_code(0), CodeClass::Clean);
        assert_eq!(classify_code(267), CodeClass::Kick);
        assert_eq!(classify_code(277), CodeClass::Kick);
        for kick in [264, 266, 273, 278, 279, 288, 304, 306] {
            assert_eq!(classify_code(kick), CodeClass::Kick, "{kick}");
        }
        for stays in [200, 276, 285, 304 + 100, 772, 773, 775] {
            assert!(!matches!(classify_code(stays), CodeClass::Kick | CodeClass::JoinError), "{stays}");
        }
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
        let v = fold(&events, 13.0);
        assert_eq!(v.state, LogState::Disconnected);
        assert!(!v.teleporting);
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
