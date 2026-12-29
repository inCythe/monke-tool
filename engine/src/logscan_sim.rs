//! Simulator for the disconnect detection: replays logs the way the phone sends
//! them and compares the detector with what the whole log proves.
//!
//! `cargo test --lib logscan_sim -- --nocapture`; with real logs:
//! `MONKE_LOGS=<folder> cargo test --lib logscan_sim -- --ignored --nocapture`.
//! `SIM_SEED=<n>` prints one stress session.

use crate::device::{CLIENT_CHARS, LINE_CHARS, LOG_MARKERS};
use crate::logscan::{LogState, SessionView, next_view, parse_line};
use std::collections::BTreeMap;

const POLLS: [f64; 3] = [3.0, 5.0, 14.0];
/// What the script puts in front of each line.
const HEAD: usize = "EV|free.nokaA|1798515262.014|".len();
/// The detector counts an epoch of 0 as "never".
const EPOCH: f64 = 1_000_000.0;
/// A loss has to show this long after its proof, plus one poll.
const LIMIT: f64 = 15.0;

// ---------------------------------------------------------------- the phone

/// The part of awk's regex the filter uses. Panics on anything else, so that a
/// new kind of pattern is noticed here instead of never matching.
struct Filter(Vec<(String, Vec<(Vec<(char, char)>, char)>)>);

impl Filter {
    fn new(pattern: &str) -> Self {
        let (mut all, mut one) = (Vec::new(), Vec::new());
        let mut it = pattern.chars().peekable();
        while let Some(c) = it.next() {
            let set = match c {
                '|' => {
                    all.push(std::mem::take(&mut one));
                    continue;
                }
                '\\' => {
                    let c = it.next().unwrap();
                    vec![(c, c)]
                }
                '.' => vec![('\0', char::MAX)],
                '[' => {
                    let body: Vec<char> = it.by_ref().take_while(|c| *c != ']').collect();
                    assert!(body[0] != '^', "teach Filter: {pattern}");
                    let (mut set, mut i) = (Vec::new(), 0);
                    while i < body.len() {
                        let range = i + 2 < body.len() && body[i + 1] == '-';
                        set.push((body[i], if range { body[i + 2] } else { body[i] }));
                        i += if range { 3 } else { 1 };
                    }
                    set
                }
                '(' | ')' | '{' | '}' | '^' | '$' | '*' | '+' | '?' => panic!("teach Filter '{c}': {pattern}"),
                c => vec![(c, c)],
            };
            one.push((set, it.next_if(|c| "*+?".contains(*c)).unwrap_or('1')));
        }
        all.push(one);
        // Plain text at the start of a pattern makes the search many times faster.
        let plain = |t: &&(Vec<(char, char)>, char)| t.1 == '1' && t.0.len() == 1 && t.0[0].0 == t.0[0].1;
        Self(all.into_iter().map(|toks: Vec<(Vec<(char, char)>, char)>| (toks.iter().take_while(plain).map(|t| t.0[0].0).collect(), toks)).collect())
    }

    fn at(toks: &[(Vec<(char, char)>, char)], text: &str) -> bool {
        let Some((set, times)) = toks.first() else { return true };
        let (least, most) = match times {
            '*' => (0, usize::MAX),
            '+' => (1, usize::MAX),
            '?' => (0, 1),
            _ => (1, 1),
        };
        let (mut rest, mut n) = (text, 0);
        loop {
            if n >= least && Self::at(&toks[1..], rest) {
                return true;
            }
            match rest.chars().next() {
                Some(c) if n < most && set.iter().any(|(a, b)| (*a..=*b).contains(&c)) => rest = &rest[c.len_utf8()..],
                _ => return false,
            }
            n += 1;
        }
    }

    fn hit(&self, text: &str) -> bool {
        self.0.iter().any(|(start, toks)| match start.as_str() {
            "" => text.char_indices().any(|(i, _)| Self::at(toks, &text[i..])),
            s if s.chars().count() == toks.len() => text.contains(s),
            s => text.match_indices(s).any(|(i, _)| Self::at(toks, &text[i..])),
        })
    }
}

/// One log line: Roblox's elapsed seconds and the line as written.
type Line = (f64, String);

struct Poll {
    at: f64,
    state: LogState,
    /// What this poll delivered.
    lines: Vec<String>,
    /// For a new Disconnected: the line that decided, or the clock.
    by: String,
}

struct Change {
    at: f64,
    from: LogState,
    to: LogState,
    lines: Vec<String>,
}

/// The lines the phone would send, cut like it cuts them.
fn sent(filter: &Filter, log: &[Line]) -> Vec<Line> {
    let keep = |l: &str| !l.contains("Log::Creator") && filter.hit(l);
    let cut = |l: &str| {
        let parts: Vec<&str> = l.splitn(3, ',').collect();
        let said = parts.get(2).and_then(|r| r.find('[').map(|at| &r[at..])).unwrap_or("");
        format!(",{}, {said}", parts.get(1).unwrap_or(&"")).chars().take(LINE_CHARS).collect()
    };
    log.iter().filter(|(_, l)| keep(l)).map(|(t, l)| (*t, cut(l))).collect()
}

/// Polls every `every` seconds until `end`, the first time at `phase`.
fn polls(sent: &[Line], every: f64, phase: f64, end: f64) -> Vec<Poll> {
    let (mut view, mut next, mut out) = (None::<SessionView>, 0, Vec::new());
    let mut at = phase;
    while at <= end {
        let upto = next + sent[next..].partition_point(|(t, _)| *t <= at);
        let mut size = 0;
        let fits = |l: &&Line| {
            size += HEAD + l.1.len() + 1;
            size <= CLIENT_CHARS
        };
        let new = &sent[upto - sent[next..upto].iter().rev().take_while(fits).count()..upto];
        next = upto;
        let events: Vec<_> = new.iter().filter_map(|(t, l)| parse_line(EPOCH + t, l)).collect();
        let fresh = view.is_none();
        let now = next_view(view.clone(), fresh, &events, EPOCH + at);
        let mut by = String::new();
        if now.state == LogState::Disconnected && out.last().is_none_or(|p: &Poll| p.state != now.state) {
            let lost = |n: usize| next_view(view.clone(), fresh, &events[..n], EPOCH + at).state == LogState::Disconnected;
            let kept = (0..=events.len()).rev().take_while(|n| lost(*n)).last().unwrap_or(0);
            by = match kept.checked_sub(1) {
                Some(n) => {
                    let line = new.iter().filter(|(t, l)| parse_line(EPOCH + t, l).is_some()).nth(n).unwrap();
                    short(&line.1).split(" connection to ").next().unwrap().split(" data:").next().unwrap().to_string()
                }
                None => "a timer".into(),
            };
        }
        out.push(Poll { at, state: now.state, lines: new.iter().map(|(_, l)| short(l)).collect(), by });
        view = Some(now);
        at += every;
    }
    out
}

/// Every change of state, with the lines of the poll that brought it.
fn replay(log: &[Line], every: f64, phase: f64) -> Vec<Change> {
    let end = log.last().map_or(0.0, |l| l.0) + every;
    let mut was = LogState::default();
    let mut out = Vec::new();
    for p in polls(&sent(&Filter::new(LOG_MARKERS), log), every, phase, end) {
        if p.state != was {
            out.push(Change { at: p.at, from: was, to: p.state, lines: p.lines });
            was = p.state;
        }
    }
    out
}

/// The message without ids and links: teleport links hold a login ticket.
fn short(line: &str) -> String {
    let text = line.split_once("] ").map_or(line, |(_, t)| t);
    let text = text.split(['\'', '?']).next().unwrap().split(": url").next().unwrap();
    text.chars().take(75).collect()
}

// --------------------------------------------------------------- the oracle

#[derive(Clone, Copy, PartialEq, Debug)]
enum Health {
    /// Connected or on its way: later lines prove it.
    Fine,
    Down,
    /// The log ends before it says.
    Unknown,
}

/// A connection that was lost. Saying so from `from` on is right, `proof` is when
/// the log says it, `until` when something new begins.
struct Loss {
    from: f64,
    proof: f64,
    until: f64,
    what: String,
}

#[derive(Default)]
struct Truth {
    /// Start of each stretch, its health and its name.
    spans: Vec<(f64, Health, &'static str)>,
    losses: Vec<Loss>,
}

fn number(text: &str, key: &str) -> Option<u32> {
    let tail = &text[text.find(key)? + key.len()..];
    let digits: String = tail.trim_start().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// What the whole log proves, read without the detector's parser.
fn oracle(log: &[Line], end: f64) -> Truth {
    let log: Vec<&Line> = log.iter().filter(|(_, l)| !l.contains("Log::Creator")).collect();
    let is_join = |l: &str| l.contains("! Joining game");
    let mut truth = Truth { spans: vec![(0.0, if log.iter().any(|l| is_join(&l.1)) { Health::Fine } else { Health::Unknown }, "starting")], ..Default::default() };
    // Each connection logs its end once; after a teleport the old one owes it.
    let (mut playing, mut owed) = (false, false);
    for (i, (t, l)) in log.iter().map(|l| (l.0, l.1.as_str())).enumerate() {
        let rest = &log[i + 1..];
        let next_join = rest.iter().find(|l| is_join(&l.1)).map(|l| l.0);
        let until = next_join.unwrap_or(end);
        if is_join(l) {
            let here = rest.iter().take_while(|l| !is_join(&l.1));
            let last_word = here.into_iter().find_map(|(t, l)| match number(l, "Disconnect code:") {
                Some(code) => Some((*t, Some(code))),
                // Roblox gives up in two lines, a few ms apart; this is the first.
                None if l.contains("Failed to connect to server at") => Some((*t, Some(279))),
                // Error 256 on the screen; no client of 62 logs came back from it.
                None if l.contains("Client has been disconnected with reason") => Some((*t, Some(256))),
                None => l.contains("Server RobloxGitHash").then_some((*t, None)),
            });
            playing = false;
            match last_word {
                Some((_, None)) => truth.spans.push((t, Health::Fine, "joining")),
                Some((proof, Some(code))) => {
                    // Until Roblox gives up it is still trying.
                    truth.spans.push((t, Health::Fine, "joining"));
                    truth.spans.push((proof, Health::Down, "failed join"));
                    truth.losses.push(Loss { from: proof, proof, until, what: format!("join failed, code {code}") });
                }
                None => truth.spans.push((t, Health::Unknown, "join without an outcome")),
            }
        } else if l.contains("Server RobloxGitHash") {
            playing = true;
            truth.spans.push((t, Health::Fine, "playing"));
        } else if l.contains("doTeleport: url") && playing {
            (playing, owed) = (false, true);
            truth.spans.push((t, if next_join.is_some() { Health::Fine } else { Health::Unknown }, "leaving"));
        } else if l.contains("Time to disconnect replication data") && std::mem::take(&mut owed) {
        } else if playing {
            let code = number(l, "disconnect with reason:").or(number(l, "Error Code:")).filter(|c| (256..=314).contains(c) && !matches!(c, 276 | 285 | 301));
            // The game's stage is left when the player goes back to the menu.
            let menu = l.contains("setStage: (stage:") && !l.contains("(stage:UGCGame)");
            if code.is_some() || menu || l.contains("Time to disconnect replication data") {
                playing = false;
                truth.spans.push((t, Health::Down, "ended"));
                truth.losses.push(Loss { from: t, proof: t, until, what: format!("ended while playing, code {code:?}") });
            }
        }
    }
    truth
}

// ---------------------------------------------------------------- the judge

struct Alarm {
    at: f64,
    /// Seconds it stood; the engine wants a disconnect twice before it acts.
    stood: f64,
    health: Health,
    span: &'static str,
    since: f64,
    cause: Vec<String>,
    by: String,
}

struct Verdict {
    /// Disconnected in a stretch that was fine or unknown.
    alarms: Vec<Alarm>,
    /// Per loss: seconds from the proof to our Disconnected; `None` = missed.
    late: Vec<Option<f64>>,
}

fn judge(truth: &Truth, polls: &[Poll]) -> Verdict {
    let mut alarms: Vec<Alarm> = Vec::new();
    let mut open = false;
    let (mut was, mut cause, mut by) = (LogState::default(), Vec::new(), String::new());
    for p in polls {
        if p.state != was {
            (cause, by) = (p.lines.clone(), p.by.clone());
        }
        was = p.state;
        let (since, health, span) = truth.spans[truth.spans.partition_point(|s| s.0 <= p.at).max(1) - 1];
        if p.state != LogState::Disconnected || health == Health::Down {
            open = false;
        } else if open && alarms.last().is_some_and(|a| a.health == health) {
            let a = alarms.last_mut().unwrap();
            a.stood = p.at - a.at;
        } else {
            open = true;
            alarms.push(Alarm { at: p.at, stood: 0.0, health, span, since: p.at - since, cause: cause.clone(), by: by.clone() });
        }
    }
    let seen = |l: &Loss| polls.iter().find(|p| p.at >= l.from && p.at <= l.until && p.state == LogState::Disconnected).map(|p| p.at - l.proof);
    Verdict { alarms, late: truth.losses.iter().map(seen).collect() }
}

// ---------------------------------------------------------------- real logs

fn read_logs(dir: &std::path::Path, out: &mut Vec<(String, Vec<Line>)>) {
    let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            read_logs(&path, out);
        } else if path.extension().is_some_and(|e| e == "log") {
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            // Threads write up to 0.2 s out of order; the phone gets the order written.
            let mut clock = 0.0f64;
            let mut lines = Vec::new();
            for l in text.lines() {
                let mut f = l.splitn(3, ',');
                let stamped = f.next().is_some_and(|d| d.len() == 24 && d.ends_with('Z'));
                if let Some(t) = f.next().and_then(|t| t.parse::<f64>().ok()).filter(|_| stamped) {
                    clock = clock.max(t);
                    lines.push((clock, l.to_string()));
                }
            }
            out.push((path.file_name().unwrap().to_string_lossy().into_owned(), lines));
        }
    }
}

fn real_logs() -> Vec<(String, Vec<Line>)> {
    let mut logs = Vec::new();
    read_logs(std::env::var("MONKE_LOGS").expect("MONKE_LOGS=<folder>").as_ref(), &mut logs);
    assert!(logs.iter().any(|l| !l.1.is_empty()), "no logs in MONKE_LOGS");
    logs
}

/// Every change of state in the real logs, at the phone's usual pace.
#[test]
#[ignore]
fn real_changes() {
    for (name, log) in real_logs() {
        println!("== {name}");
        for c in replay(&log, 3.0, 0.0) {
            println!("{:>9.1} {:?} -> {:?}  {:?}", c.at, c.from, c.to, c.lines);
        }
    }
}

#[test]
#[ignore]
fn real_logs_are_judged_right() {
    let filter = Filter::new(LOG_MARKERS);
    let (mut wrong, mut runs, mut losses) = (0, 0, 0);
    for (name, log) in real_logs() {
        let Some(last) = log.last() else { continue };
        let (sent, mut alarms, mut late) = (sent(&filter, &log), BTreeMap::<_, Vec<(Alarm, f64)>>::new(), BTreeMap::<_, Vec<_>>::new());
        let mut n = 0;
        println!("== {name}, {:.0} s", last.0);
        for every in POLLS {
            for part in 0..6 {
                let end = last.0 + every;
                let truth = oracle(&log, end);
                let v = judge(&truth, &polls(&sent, every, every * part as f64 / 6.0, end));
                n += 1;
                for a in v.alarms {
                    alarms.entry((a.health == Health::Unknown, a.span, a.by.clone())).or_default().push((a, every));
                }
                for (l, s) in truth.losses.iter().zip(v.late) {
                    late.entry((l.proof as u64, format!("{} at {:.1}, begun {:.1}", l.what, l.proof, l.from))).or_default().push((s, l.until - l.proof, every));
                }
            }
        }
        runs += n;
        for ((unknown, span, by), all) in alarms {
            wrong += if unknown { 0 } else { all.len() };
            let min = |f: fn(&Alarm) -> f64| all.iter().map(|a| f(&a.0)).fold(f64::MAX, f64::min);
            let max = |f: fn(&Alarm) -> f64| all.iter().map(|a| f(&a.0)).fold(0.0, f64::max);
            println!("  {} in {}/{n} runs while {span}: at {:.1}..{:.1} ({:.1}..{:.1} s into it), stood {:.0}..{:.0} s, by {by}", if unknown { "unproven" } else { "FALSE" }, all.len(), min(|a| a.at), max(|a| a.at), min(|a| a.since), max(|a| a.since), min(|a| a.stood), max(|a| a.stood));
            println!("      e.g. {:?}", all[0].0.cause);
        }
        // The log can't tell, but a client stuck in one of these may want a look.
        let ends = oracle(&log, last.0).spans;
        for (i, (from, ..)) in ends.iter().enumerate().filter(|(_, s)| s.2 == "join without an outcome") {
            let silent = ends.get(i + 1).map_or(last.0, |s| s.0) - from;
            println!("  open: join at {from:.1}, neither loaded nor failed in the {silent:.0} s of log after it");
        }
        for ((_, what), all) in late {
            losses += 1;
            let seen: Vec<f64> = all.iter().filter_map(|s| s.0).collect();
            // Too close to the end of the log, nobody could have said it in time.
            let bad = all.iter().filter(|(s, room, every)| s.map_or(*room >= LIMIT + every, |s| s > LIMIT + every)).count();
            wrong += bad;
            println!("  loss: {what}: seen in {}/{n} runs, {:+.1}..{:+.1} s from the proof, {bad} MISSED OR LATE", seen.len(), seen.iter().copied().fold(f64::MAX, f64::min), seen.iter().copied().fold(f64::MIN, f64::max));
        }
    }
    println!("{runs} runs, {losses} losses, {wrong} wrong");
    assert_eq!(wrong, 0, "false, missed or late: see above");
}

// ------------------------------------------------------------------- stress

/// splitmix64
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn within(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    /// Mostly short, now and then long, as waits are.
    fn skewed(&mut self, a: f64, b: f64) -> f64 {
        a * (b / a).powf(self.unit())
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.next() as usize % of.len()]
    }
}

/// How a session ends, and whether real logs show it (else it is only counted).
const KINDS: [(&str, bool); 11] = [
    ("goes on", true),
    ("join fails, 279", true),
    ("closed after accepted", true),
    // 3 times on 2026-12-29: no `Client:Disconnect`, no `Time to disconnect`, no code.
    ("dropped after accepted, 256", true),
    ("kicked while playing", true),
    ("log ends midway", true),
    ("IsTeleporting from a script", true),
    // Never seen to work, but Roblox tries it.
    ("RakNet fallback works", true),
    // 2026-12-29, six clients teleporting at once: 0.12.3 restarted five of them.
    ("slow phone", true),
    // Never seen in a real log: guesses about what could come.
    ("IsTeleporting without the script tag", false),
    ("cold join fails, 279", false),
];

struct Session {
    kind: usize,
    log: Vec<Line>,
    truth: Truth,
    end: f64,
}

struct Maker {
    rng: Rng,
    log: Vec<Line>,
    truth: Truth,
}

impl Maker {
    fn say(&mut self, t: f64, tag: &str, text: &str) {
        self.log.push((t, format!("2026-01-01T00:00:00.000Z,{t:.6},a1b2,6,Info [{tag}] {text}")));
    }

    fn address(&mut self) -> String {
        format!("{}|{}", self.rng.pick(&["192.0.2.33", "198.51.100.33", "203.0.113.33"]), 50000 + self.rng.next() % 9)
    }

    fn join(&mut self, t: f64) {
        let id = self.rng.next();
        self.say(t, "FLog::Output", &format!("! Joining game '{:08x}-0000-4000-8000-{:012x}' place 1234567890 at 10.0.0.1", id as u32, id >> 32));
    }

    /// Returns when the server's second answer comes; nothing else happens before it.
    fn accepted(&mut self, t: f64, at: &str) -> f64 {
        self.say(t, "DFLog::NetworkClient", &format!("Connection accepted from {at}"));
        let peer = t + self.rng.skewed(0.2, 8.0);
        self.say(peer, "FLog::Network", "Assigned peer id = 5");
        peer + 0.1
    }

    /// The end of the connection in use; returns when its last line comes.
    fn closing(&mut self, t: f64, longest: f64, at: &str) -> f64 {
        let live = t + self.rng.skewed(0.01, longest);
        let closed = live + self.rng.skewed(0.01, 2.3);
        self.say(t, "DFLog::NetworkClient", "Client:Disconnect");
        self.say(live, "FLog::Network", "Time to disconnect replication data: 12.345678");
        self.say(closed, "DFLog::RbxTransportRnaExpConnection", &format!("Closing connection to {}", at.replace('|', ":")));
        closed
    }

    fn no_answer(&mut self, t: f64) -> f64 {
        self.say(t, "DFLog::NetworkClient", "RbxTransport connection closed, falling back to RakNet. Reason: NoResponse: 1 (No Response)");
        let proof = t + self.rng.within(20.0, 40.0);
        self.say(proof, "DFLog::NetworkClient", "Failed to connect to server after falling back from RbxTransport to RakNet. Disconnect code: 279. Original connection failure reason: NoResponse: 1 (No Response)");
        proof
    }

    fn lose(&mut self, from: f64, proof: f64) {
        self.truth.spans.push((from, Health::Down, "lost"));
        self.truth.losses.push(Loss { from, proof, until: f64::MAX, what: String::new() });
    }
}

fn session(seed: u64) -> Session {
    let mut m = Maker { rng: Rng(seed), log: Vec::new(), truth: Truth::default() };
    let kind = (seed % KINDS.len() as u64) as usize;
    let is = |k: &str| KINDS[kind].0 == k;
    m.truth.spans.push((0.0, Health::Fine, "starting"));
    let mut t = m.rng.within(14.0, 25.0);
    m.say(4.0, "FLog::SingleSurfaceApp", "setStage: (stage:Native)");
    let stage = t + m.rng.within(-3.0, 5.0);
    m.say(stage, "FLog::SingleSurfaceApp", "setStage: (stage:UGCGame)");
    m.join(t);
    m.truth.spans.push((t, Health::Fine, "joining"));
    let mut server = m.address();
    if is("cold join fails, 279") {
        let falls = t + m.rng.within(11.0, 35.0);
        let proof = m.no_answer(falls);
        m.lose(proof, proof);
        return finish(m, kind, proof);
    }
    t += m.rng.skewed(0.1, 6.0);
    let answered = m.accepted(t, &server.clone());
    t = (t + m.rng.skewed(5.0, 60.0)).max(answered);
    let teleports = 1 + m.rng.next() % 3;
    for n in 0..=teleports {
        // In game.
        m.say(t, "FLog::Output", "Server RobloxGitHash: 0000000000000000000000000000000000000000");
        m.truth.spans.push((t, Health::Fine, "playing"));
        if m.rng.chance(0.3) {
            let at = t + m.rng.within(0.0, 20.0);
            m.say(at, "FLog::CreatorOutput", "Lost connection with reason, Error Code: 277");
        }
        let last = n == teleports;
        t += m.rng.skewed(if last { 3.0 } else { 20.0 }, 200.0);
        if last {
            if is("kicked while playing") {
                let code = m.rng.pick(&[267, 277, 278, 288]);
                m.say(t, "FLog::Network", &format!("Sending disconnect with reason: {code}"));
                let gone = t + 0.05;
                m.closing(gone, 9.0, &server.clone());
                m.lose(t, t);
            }
            break;
        }
        // To the next server.
        let start = t;
        let join = start + m.rng.skewed(1.0, 90.0);
        let finish_at = m.rng.within(start + 0.05, join - 0.3);
        m.say(start, "FLog::UgcExperienceController", "UgcExperienceController: doTeleport: url https://example.invalid/");
        m.say(finish_at, "FLog::UgcExperienceController", "UgcExperienceController: finishTeleportWithJoinScriptPayload: begin");
        let left = join - m.rng.within(0.02, 0.2);
        m.say(left, "FLog::SessionTransitionFSM", "Teleported.");
        m.join(join);
        m.truth.spans.push((start, Health::Fine, "leaving"));
        for (what, tag) in [("IsTeleporting from a script", "FLog::CreatorError"), ("IsTeleporting without the script tag", "FLog::Output")] {
            if is(what) {
                let at = m.rng.within(start + 0.05, left);
                m.say(at, tag, "Error: raiseTeleportInitFailedEvent: Teleport failed because The previous teleport is in processing (IsTeleporting)");
            }
        }
        // The old server's end, before the join (20.6 s at most in real logs) or after.
        let old = server.clone();
        let from = if m.rng.chance(0.5) { join - m.rng.within(0.2, (join - start - 0.1).clamp(0.3, 30.0)) } else { join + m.rng.within(0.0, 25.0) };
        let longest = m.rng.pick(&[0.2, 3.0, 12.5]);
        let old_done = m.closing(from.max(start + 0.1), longest, &old);
        // Its remains; on a slow phone long after the new game has loaded.
        if m.rng.chance(0.8) {
            let at = if m.rng.chance(0.1) { join + m.rng.within(40.0, 110.0) } else { old_done + m.rng.skewed(0.5, 12.0) };
            let gone = at + m.rng.skewed(0.2, 22.0);
            m.say(at, "DFLog::NetworkClient", "Client:Disconnect");
            m.say(gone, "DFLog::MegaReplicatorLogDisconnectCleanUpLog", "Destroying MegaReplicator.");
        }
        // One server farm answers for all its servers.
        if !m.rng.chance(0.4) {
            server = m.address();
        }
        let ends = n + 1 == teleports;
        if ends && is("join fails, 279") {
            let falls = join + m.rng.within(11.0, 35.0);
            let proof = m.no_answer(falls);
            m.truth.spans.push((join, Health::Fine, "joining"));
            m.lose(proof, proof);
            return finish(m, kind, proof);
        }
        let mut accept = join + m.rng.skewed(0.1, 6.0);
        if is("RakNet fallback works") {
            let falls = join + m.rng.within(11.0, 35.0);
            m.say(falls, "DFLog::NetworkClient", "RbxTransport connection closed, falling back to RakNet. Reason: NoResponse: 1 (No Response)");
            accept = falls + m.rng.within(0.5, 10.0);
        }
        if is("slow phone") {
            accept = join + m.rng.within(6.0, 75.0);
            if m.rng.chance(0.5) {
                m.say(join + 0.7, "DFLog::RbxTransportRnaExpConnection", &format!("{}. Handshake complete. scid=ab, dcid=cd", server.replace('|', ":")));
            }
        }
        let answered = m.accepted(accept, &server.clone());
        t = (accept + m.rng.skewed(5.0, if is("slow phone") { 120.0 } else { 60.0 })).max(answered);
        if ends && is("dropped after accepted, 256") {
            // The old connection may still be closing.
            let at = accept + m.rng.within(0.5, 20.0);
            m.log.retain(|l| l.0 < at || !l.1.contains("Assigned peer id"));
            m.say(at, "FLog::Network", "Client has been disconnected with reason: Disconnected from game, please reconnect");
            let shown = at + m.rng.within(0.05, 0.8);
            m.say(shown, "FLog::Output", "Session Transition FSM: Error Occurred.");
            m.truth.spans.push((join, Health::Fine, "joining"));
            m.lose(at, at);
            return finish(m, kind, at);
        }
        if ends && is("closed after accepted") {
            // After the old one's end: before it, nobody could tell the two apart.
            let at = (accept + m.rng.within(1.0, 20.0)).max(old_done + 0.1).max(answered);
            let proof = m.closing(at, 2.0, &server.clone());
            m.truth.spans.push((join, Health::Fine, "joining"));
            m.lose(at, proof);
            return finish(m, kind, proof);
        }
        m.truth.spans.push((join, Health::Fine, "joining"));
    }
    finish(m, kind, t)
}

fn finish(mut m: Maker, kind: usize, t: f64) -> Session {
    m.log.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = m.log.last().unwrap().0.max(t) + 60.0;
    if KINDS[kind].0 == "log ends midway" {
        let cut = m.rng.within(m.log[0].0 + 1.0, t);
        m.log.retain(|l| l.0 <= cut);
        m.truth.spans.retain(|s| s.0 <= cut);
        // Silence while playing is normal; in a teleport nobody knows.
        if let Some(s) = m.truth.spans.last_mut().filter(|s| s.2 != "playing") {
            let span = s.2;
            m.truth.spans.push((cut, Health::Unknown, span));
        }
        end = cut + 60.0;
    }
    Session { kind, log: m.log, truth: m.truth, end }
}

/// Seconds as `count, median, 95 %, longest`.
fn spread(all: &mut [f64]) -> String {
    all.sort_by(f64::total_cmp);
    let at = |p: f64| all.get(((all.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(0.0);
    format!("{} seen, {:+.1} median, {:+.1} 95 %, {:+.1} longest", all.len(), at(0.5), at(0.95), at(1.0))
}

#[test]
fn stress() {
    const SESSIONS: u64 = 4500;
    let filter = Filter::new(LOG_MARKERS);
    let one = std::env::var("SIM_SEED").ok().and_then(|s| s.parse::<u64>().ok());
    let seeds = one.map_or(0..SESSIONS, |s| s..s + 1);
    let mut kinds = BTreeMap::<usize, (u32, u32, u32, u32, Vec<f64>)>::new();
    // By cause: count, worst standing time and its seed.
    let mut causes = BTreeMap::<(bool, &str, String), (u32, f64, u64)>::new();
    // The slower the polls, the more lines the phone's limit drops.
    let mut pace = POLLS.map(|p| (p, 0, 0));
    let (mut worst, mut wrong, mut dropped, mut runs) = (Vec::<(f64, u64, f64, &str)>::new(), 0, 0, 0);
    let started = std::time::Instant::now();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get()) as u64;
    let work = |seed: u64| {
        let s = session(seed);
        let sent = sent(&filter, &s.log);
        let mut rng = Rng(!seed);
        let runs = POLLS.map(|every| {
            let all = polls(&sent, every, rng.within(0.0, every), s.end);
            (every, judge(&s.truth, &all), if one.is_some() { all } else { Vec::new() })
        });
        (seed, s, runs)
    };
    let mut done: Vec<_> = std::thread::scope(|scope| {
        let part = |n| seeds.clone().filter(move |s| s % cores == n);
        let jobs: Vec<_> = (0..cores).map(|n| (part(n), &work)).map(|(p, work)| scope.spawn(move || p.map(work).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    done.sort_by_key(|d| d.0);
    for (seed, s, polled) in done {
        let k = kinds.entry(s.kind).or_default();
        let (kind, seen) = KINDS[s.kind];
        for (every, v, all) in polled {
            if one.is_some() {
                s.log.iter().filter(|_| every == POLLS[0]).for_each(|(t, l)| println!("{t:>8.1} {}", short(l)));
                println!("-- every {every} s: false/unproven at {:?}, late {:?}", v.alarms.iter().map(|a| (a.at.round(), a.span)).collect::<Vec<_>>(), v.late);
                all.windows(2).filter(|w| w[0].state != w[1].state).for_each(|w| println!("{:>8.1} {:?}", w[1].at, w[1].state));
            }
            runs += 1;
            let at = pace.iter_mut().find(|p| p.0 == every).unwrap();
            at.1 += (seen && v.alarms.iter().any(|a| a.health == Health::Fine)) as u32;
            at.2 += (seen && v.late.iter().any(|l| l.is_none_or(|s| s > LIMIT + every))) as u32;
            k.0 += 1;
            k.1 += v.alarms.iter().any(|a| a.health == Health::Fine) as u32;
            k.2 += v.alarms.iter().any(|a| a.health == Health::Unknown) as u32;
            for a in v.alarms.iter().filter(|a| a.health == Health::Fine) {
                wrong += seen as u32;
                let c = causes.entry((!seen, a.span, a.by.clone())).or_insert((0, -1.0, 0));
                c.0 += 1;
                if a.stood > c.1 {
                    (c.1, c.2) = (a.stood, seed);
                }
            }
            for late in v.late {
                k.4.extend(late);
                // Missed counts as late as the simulation lasted.
                let secs = late.unwrap_or(f64::MAX);
                if secs > LIMIT + every {
                    k.3 += 1;
                    // A whole teleport and its end between two polls don't fit in one answer.
                    // The engine's time limit for teleports ends those.
                    if every > 3.0 { dropped += seen as u32 } else { wrong += seen as u32 }
                    if seen {
                        worst.push((secs, seed, every, kind));
                    }
                }
            }
        }
    }
    println!("{runs} runs in {:.1} s. Per kind: runs, with a false disconnect, with an unproven one, losses missed or late", started.elapsed().as_secs_f64());
    for (k, (n, bad, open, late, secs)) in &mut kinds {
        let (name, seen) = KINDS[*k];
        println!("{name:<38} {n:>5} {bad:>5} {open:>5} {late:>5}  {}{}", if secs.is_empty() { String::new() } else { spread(secs) }, if seen { "" } else { "  (not asserted)" });
    }
    for (every, bad, late) in pace {
        println!("polled every {every} s: {bad} runs with a false disconnect, {late} missed or late (asserted kinds)");
    }
    println!("False disconnects by cause: count, longest and its seed");
    for ((guess, span, by), (n, stood, seed)) in &causes {
        println!("{n:>5}  while {span}, by {by}: {stood:.0} s, seed {seed}{}", if *guess { "  (not asserted)" } else { "" });
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut told = BTreeMap::<&str, u32>::new();
    for (secs, seed, every, kind) in &worst {
        let n = told.entry(kind).or_default();
        *n += 1;
        if *n > 3 {
            continue;
        }
        println!("late: {kind}, seed {seed}, every {every} s: {}", if *secs == f64::MAX { "missed".into() } else { format!("{secs:.1} s") });
    }
    assert!(dropped <= runs / 500, "{dropped} missed or late with slow polls");
    assert_eq!(wrong, 0, "false, missed or late: see above, SIM_SEED=<seed> shows one");
}

// ------------------------------------------------------- the simulator itself

/// The script still filters the way it is done here.
#[test]
fn phone_limits() {
    let src = include_str!("device.rs");
    assert!(src.contains("!~ /Log::Creator/"));
    let f = Filter::new(r"a\.b|[Bb]anned|code: [1-9]+x|setStage: \(s");
    for (text, hit) in [("xa.b", true), ("aXb", false), ("is Banned", true), ("code: 27x", true), ("code: x", false), ("setStage: (s", true)] {
        assert_eq!(f.hit(text), hit, "{text}");
    }
    Filter::new(LOG_MARKERS);
}

/// Two independent answers to the same logs: what the generator meant and what the
/// oracle reads. Not for a loss without a code before loading, which it can't prove.
#[test]
fn oracle_agrees_with_the_generator() {
    for seed in 0..2000 {
        let s = session(seed);
        if matches!(KINDS[s.kind].0, "closed after accepted" | "log ends midway") {
            continue;
        }
        let read = oracle(&s.log, s.end);
        let proofs = |t: &Truth| t.losses.iter().map(|l| (l.proof * 1000.0) as u64).collect::<Vec<_>>();
        let down = |t: &Truth| t.spans.iter().filter(|s| s.1 != Health::Fine).map(|s| (s.0 * 1000.0) as u64).collect::<Vec<_>>();
        assert_eq!((proofs(&read), down(&read)), (proofs(&s.truth), down(&s.truth)), "seed {seed}");
    }
}
