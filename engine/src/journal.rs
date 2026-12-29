//! Activity on disk, for the ZIP that "Save Roblox logs" makes.
//!
//! The page's lines live in memory: every start of monitoring clears them and
//! they end with Monke's process. Here they are kept across both, with notes
//! that only matter to whoever looks for a wrong verdict.
//!
//! Callers hand a line over and go on; one thread writes. It sleeps until there
//! is a line, so nothing is written while nothing happens.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::model::Level;
use crate::robloxlogs::SECRETS;

const FILE: &str = "activity.txt";
/// What [`FILE`] was before it got full.
const OLD: &str = "activity-old.txt";
const MAX_BYTES: u64 = 512 * 1024;
const MAX_LINE: usize = 1000;
/// Lines that may wait for the disk; beyond that they are counted, not kept.
const WAITING: usize = 1024;
/// Marker lines remembered per client.
const MARKERS: usize = 8;

enum Msg {
    Line(String),
    /// Copy everything written so far to this file.
    Copy(PathBuf, SyncSender<Result<(), String>>),
    /// Forget everything written so far.
    Clear(SyncSender<Result<(), String>>),
}

struct Journal {
    tx: SyncSender<Msg>,
}

static JOURNAL: OnceLock<Journal> = OnceLock::new();
static LOST: AtomicU32 = AtomicU32::new(0);
static SEEN: Mutex<Option<HashMap<String, VecDeque<String>>>> = Mutex::new(None);

impl Journal {
    fn new(dir: &Path, max: u64) -> std::io::Result<Self> {
        let (tx, rx) = sync_channel(WAITING);
        let dir = dir.to_path_buf();
        std::thread::Builder::new().name("journal".into()).spawn(move || run(&dir, max, &rx))?;
        Ok(Self { tx })
    }

    fn add(&self, tag: &str, text: &str) {
        let line = format!("{}  {tag:<4}  {}\n", stamp(now()), redact(text));
        if self.tx.try_send(Msg::Line(line)).is_err() {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn save(&self, to: &Path) -> Result<(), String> {
        self.ask(|tx| Msg::Copy(to.into(), tx))
    }

    fn clear(&self) -> Result<(), String> {
        self.ask(Msg::Clear)
    }

    fn ask(&self, msg: impl FnOnce(SyncSender<Result<(), String>>) -> Msg) -> Result<(), String> {
        let (tx, rx) = sync_channel(1);
        self.tx.try_send(msg(tx)).map_err(|_| "the phone's storage is too slow")?;
        rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the phone's storage is too slow")?
    }
}

/// Starts the journal in `dir`. Until then, and on the desktop, nothing is kept.
pub fn open(dir: &Path) {
    let Ok(journal) = Journal::new(dir, MAX_BYTES) else { return };
    if JOURNAL.set(journal).is_ok() {
        note(&format!("Monke {} started as process {}", env!("CARGO_PKG_VERSION"), std::process::id()));
    }
}

/// A line that is on the Activity page too.
pub fn line(level: Level, text: &str) {
    if let Some(j) = JOURNAL.get() {
        j.add(level.tag().trim(), text);
    }
}

/// A line for the file only.
pub fn note(text: &str) {
    if let Some(j) = JOURNAL.get() {
        j.add("NOTE", text);
    }
}

/// Copies the whole journal, oldest line first, to the file `to`.
pub fn save(to: &Path) -> Result<(), String> {
    JOURNAL.get().ok_or("there is none")?.save(to)
}

/// Deletes the journal.
pub fn clear() -> Result<(), String> {
    JOURNAL.get().ok_or("there is none")?.clear()
}

/// Remembers a raw marker line of a client, as evidence for the next verdict.
pub fn marker(pkg: &str, epoch: f64, raw: &str) {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let lines = seen.get_or_insert_default().entry(pkg.to_string()).or_default();
    if lines.len() == MARKERS {
        lines.pop_front();
    }
    lines.push_back(format!("{} {}", stamp(epoch), raw.trim()));
}

/// The client's last marker lines, oldest first. [`note`] takes the secrets out.
pub fn markers(pkg: &str) -> Vec<String> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.as_ref().and_then(|s| s.get(pkg)).map(|l| l.iter().cloned().collect()).unwrap_or_default()
}

/// UTC with milliseconds, the way Roblox's own logs write it.
pub fn stamp(epoch: f64) -> String {
    let ms = (epoch.max(0.0) * 1000.0).round() as i64;
    let secs = crate::apis::iso_from_epoch(ms / 1000);
    format!("{}.{:03}Z", secs.trim_end_matches('Z'), ms % 1000)
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// One line without secrets. Of an address only the host stays: a webhook's
/// path is its password, and a server link has its code in there.
fn redact(text: &str) -> String {
    let words: Vec<String> = text.split_whitespace().map(host_only).collect();
    let mut line = words.join(" ");
    // Same length in bytes, so a place in it is one in the line.
    let low = line.to_ascii_lowercase();
    if let Some(end) = SECRETS.iter().filter_map(|s| low.find(s).map(|at| at + s.len())).min().filter(|end| *end < line.len()) {
        line.truncate(end);
        line.push_str(" [left out by Monke]");
    }
    if line.len() > MAX_LINE {
        let end = (0..=MAX_LINE).rev().find(|i| line.is_char_boundary(*i)).unwrap_or(0);
        line.truncate(end);
        line.push('…');
    }
    line
}

fn host_only(word: &str) -> String {
    let Some((scheme, rest)) = word.split_once("://") else { return word.to_string() };
    match rest.find(['/', '?', '#', '@']) {
        Some(end) if rest[end..].starts_with('@') => format!("{scheme}://[left out]"),
        Some(end) if end + 1 < rest.len() => format!("{scheme}://{}/[left out]", &rest[..end]),
        _ => word.to_string(),
    }
}

fn run(dir: &Path, max: u64, rx: &Receiver<Msg>) {
    while let Ok(first) = rx.recv() {
        let mut text = String::new();
        let mut next = Some(first);
        // Whatever came meanwhile goes in one write.
        while let Some(msg) = next {
            match msg {
                Msg::Line(l) => text.push_str(&l),
                Msg::Copy(to, answer) => {
                    write(dir, max, &std::mem::take(&mut text));
                    let _ = answer.try_send(copy(dir, &to));
                }
                Msg::Clear(answer) => {
                    text.clear();
                    let _ = answer.try_send(wipe(dir));
                }
            }
            next = if text.len() < 64 * 1024 { rx.try_recv().ok() } else { None };
        }
        write(dir, max, &text);
    }
}

fn write(dir: &Path, max: u64, text: &str) {
    let lost = LOST.swap(0, Ordering::Relaxed);
    if text.is_empty() && lost == 0 {
        return;
    }
    let mut text = text.to_string();
    if lost > 0 {
        text.push_str(&format!("{}  NOTE  {lost} line(s) missing here: the storage was too slow\n", stamp(now())));
    }
    let path = dir.join(FILE);
    let _ = std::fs::create_dir_all(dir);
    let len = std::fs::metadata(&path).map_or(0, |m| m.len());
    if len > 0 && len + text.len() as u64 > max {
        let _ = std::fs::rename(&path, dir.join(OLD));
    }
    // A full or broken disk must not stop Monke; the next line tries again.
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(&path) {
        let _ = f.write_all(text.as_bytes());
        // The phone itself may go down next.
        let _ = f.sync_data();
    }
}

fn wipe(dir: &Path) -> Result<(), String> {
    for name in [OLD, FILE] {
        match std::fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("it could not be deleted: {e}")),
            _ => {}
        }
    }
    Ok(())
}

fn copy(dir: &Path, to: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("it could not be read: {e}");
    let mut out = std::fs::File::create(to).map_err(fail)?;
    let mut size = 0;
    for name in [OLD, FILE] {
        match std::fs::File::open(dir.join(name)) {
            Ok(mut f) => size += std::io::copy(&mut f, &mut out).map_err(fail)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(fail(e)),
        }
    }
    if size == 0 { Err("it is empty".into()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("monke-journal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn saved(j: &Journal, dir: &Path) -> String {
        let to = dir.join("copy.txt");
        j.save(&to).unwrap();
        std::fs::read_to_string(to).unwrap()
    }

    #[test]
    fn lines_outlive_the_process() {
        let dir = folder("restart");
        std::fs::create_dir_all(&dir).unwrap();
        let first = Journal::new(&dir, MAX_BYTES).unwrap();
        assert_eq!(first.save(&dir.join("copy.txt")), Err("it is empty".into()));
        first.add("INFO", "engine started");
        first.add("ACT", "monitoring stopped: closed 6 client(s)");
        assert_eq!(saved(&first, &dir).lines().count(), 2);
        drop(first);
        let second = Journal::new(&dir, MAX_BYTES).unwrap();
        second.add("NOTE", "started again");
        let text = saved(&second, &dir);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].starts_with("20") && lines[0].ends_with("Z  INFO  engine started"), "{text}");
        assert!(lines[1].ends_with("Z  ACT   monitoring stopped: closed 6 client(s)"), "{text}");
        assert!(lines[2].ends_with("  NOTE  started again"), "{text}");
        second.clear().unwrap();
        second.add("NOTE", "after");
        let text = saved(&second, &dir);
        assert!(text.lines().count() == 1 && text.ends_with("after\n"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_files_of_limited_size_hold_the_newest_lines() {
        let dir = folder("size");
        std::fs::create_dir_all(&dir).unwrap();
        let j = Journal::new(&dir, 2000).unwrap();
        for n in 0..300 {
            j.add("INFO", &format!("line {n}"));
            // One write each, as when lines come one by one.
            saved(&j, &dir);
        }
        let text = saved(&j, &dir);
        for name in [FILE, OLD] {
            let len = std::fs::metadata(dir.join(name)).unwrap().len();
            assert!(len <= 2000, "{name} has {len} bytes");
        }
        let numbers: Vec<u32> = text.lines().map(|l| l.rsplit(' ').next().unwrap().parse().unwrap()).collect();
        assert_eq!(numbers.last(), Some(&299));
        assert!(numbers.len() > 40 && numbers.windows(2).all(|w| w[1] == w[0] + 1), "{numbers:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_secret_is_written() {
        for (text, keeps) in [
            // What ureq says about an address without https in front of it.
            ("webhook: webhook failed: bad uri: discord.com/api/webhooks/1/SECRET is missing scheme", "webhook failed: bad uri: discord.com/api/webhooks/"),
            ("webhook failed: https://discord.com/api/webhooks/1/SECRET?wait=true timed out", "https://discord.com/[left out] timed out"),
            ("launch failed: roblox://placeId=5&linkCode=SECRET", "launch failed"),
            ("open https://www.roblox.com/games/5?privateServerLinkCode=SECRET now", "https://www.roblox.com/[left out] now"),
            ("proxy http://me:SECRET@host.net/x failed", "proxy http://"),
            ("proxy http://SECRET@host.net/x failed", "proxy http://[left out] failed"),
            (",139.7,455f1d50,6 [FLog::U] doTeleport: joinScriptUrl https://x/Join.ashx?ticket=SECRET", "doTeleport: joinScriptUrl"),
            (".ROBLOSECURITY=_|WARNING:-DO-NOT|_SECRET", ".ROBLOSECURITY"),
            ("a\nCookie: SECRET", "a Cookie"),
        ] {
            let out = redact(text);
            assert!(out.contains(keeps) && !out.contains("SECRET") && !out.contains('\n'), "{out}");
        }
        for text in [
            "PlayerOne: error in Roblox's log: Sending disconnect with reason: 279",
            ",139.7,455f1d50,6,Info [DFLog::NetworkClient] Connection accepted from 128.116.33.33|55890",
            "webhook status posted (123)",
        ] {
            assert_eq!(redact(text), text);
        }
        assert!(redact(&"ü".repeat(2000)).len() <= MAX_LINE + '…'.len_utf8());
    }

    #[test]
    fn the_last_marker_lines_of_each_client_are_kept() {
        assert!(markers("journal.testA").is_empty());
        for n in 0..12 {
            marker("journal.testA", 1_798_515_262.0 + n as f64, &format!(",{n},x,6 [FLog::Network] n{n}"));
        }
        marker("journal.testB", 1.5, "other");
        let lines = markers("journal.testA");
        assert_eq!(lines.len(), MARKERS);
        assert!(lines[0].ends_with(" n4") && lines[7].ends_with(" n11"), "{lines:?}");
        assert_eq!(markers("journal.testB"), ["1970-01-01T00:00:01.500Z other"]);
    }

    /// The version in the journal and in Discord messages is the engine's own.
    #[test]
    fn the_engine_has_the_apps_version() {
        let gradle = include_str!("../../android/app/build.gradle.kts");
        assert!(gradle.contains(&format!("versionName = \"{}\"", env!("CARGO_PKG_VERSION"))));
    }

    #[test]
    fn times_look_like_the_ones_in_roblox_logs() {
        assert_eq!(stamp(1_798_515_262.0149), "2026-12-29T03:34:22.015Z");
        assert_eq!(stamp(1_798_515_262.9996), "2026-12-29T03:34:23.000Z");
    }
}
