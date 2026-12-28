//! Asks Roblox whether an account can still be used, so Monke does not restart
//! a client for ever that will never get into a game.
//!
//! Two questions: is the account banned (public), and does Roblox still accept
//! the login saved on this phone. The login goes to roblox.com only.
use crate::model::{Config, Level, Status};
use crate::state::{SharedRef, lock, log};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// Banned or moderated by Roblox.
    Locked,
    /// Roblox ended this login; it also does that when it locks an account for
    /// its safety. Only signing in again helps.
    Expired,
}

impl Block {
    /// The account's `detail` while it is stopped; `state::account_label`
    /// turns it into the word the screens show.
    pub fn detail(self) -> &'static str {
        match self {
            Block::Locked => "locked (stopped)",
            Block::Expired => "login expired (stopped)",
        }
    }

    pub fn from_detail(detail: &str) -> Option<Self> {
        [Block::Locked, Block::Expired].into_iter().find(|b| b.detail() == detail)
    }

    pub fn sentence(self) -> &'static str {
        match self {
            Block::Locked => "was locked by Roblox and is no longer restarted",
            Block::Expired => "was signed out by Roblox and has to sign in again",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Fine,
    Blocked(Block),
    /// No clear answer: change nothing.
    Unknown,
}

/// From what the two questions returned: the public profile's `isBanned`, and
/// the HTTP status of "who am I" with the saved login (`None` = not asked).
fn judge(banned: Option<bool>, who_am_i: Option<u16>) -> Answer {
    match (banned, who_am_i) {
        (Some(true), _) | (_, Some(403)) => Answer::Blocked(Block::Locked),
        (_, Some(401)) => Answer::Blocked(Block::Expired),
        (_, Some(200)) => Answer::Fine,
        _ => Answer::Unknown,
    }
}

fn ask(user_id: &str, cookie: Option<&str>) -> Answer {
    let agent = crate::apis::agent();
    let banned = agent
        .get(format!("https://users.roblox.com/v1/users/{}", user_id.trim()))
        .call()
        .ok()
        .and_then(|mut r| r.body_mut().read_json::<Value>().ok())
        .and_then(|v| v["isBanned"].as_bool());
    let who = cookie.and_then(|c| {
        let r = agent
            .get("https://users.roblox.com/v1/users/authenticated")
            .header("Cookie", format!(".ROBLOSECURITY={c}"))
            .config()
            // The login must not follow a redirect to another address.
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .call();
        r.ok().map(|r| r.status().as_u16())
    });
    judge(banned, who)
}

#[derive(Default)]
struct Entry {
    block: Option<Block>,
    asked: Option<Instant>,
    /// Refused logins in a row; one alone can be a hiccup.
    refused: u32,
}

impl Entry {
    fn take(&mut self, a: Answer, sure: bool) {
        self.asked = Some(Instant::now());
        match a {
            Answer::Fine => (self.block, self.refused) = (None, 0),
            Answer::Blocked(Block::Expired) => {
                self.refused += 1;
                if self.refused >= 2 || sure {
                    self.block = Some(Block::Expired);
                }
            }
            Answer::Blocked(b) => (self.block, self.refused) = (Some(b), 0),
            Answer::Unknown => {}
        }
    }

    fn due(&self, in_trouble: bool) -> bool {
        let wait = match self {
            Entry { refused: 1, block: None, .. } => 20,
            _ if in_trouble && self.block.is_none() => 90,
            _ => 600,
        };
        self.asked.is_none_or(|t| t.elapsed() >= Duration::from_secs(wait))
    }
}

static SEEN: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut HashMap<String, Entry>) -> R) -> R {
    f(SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

fn key(user: &str) -> String {
    user.trim().to_ascii_lowercase()
}

/// Logged out: the next login is another one, whatever was wrong with this one.
/// A locked account stays locked.
pub fn forget_login(user: &str) {
    with(|m| {
        if let Some(e) = m.get_mut(&key(user)).filter(|e| e.block == Some(Block::Expired) || e.block.is_none()) {
            *e = Entry::default();
        }
    });
}

/// Why this account can't play, as far as Roblox said.
pub fn block(user: &str) -> Option<Block> {
    with(|m| m.get(&key(user)).and_then(|e| e.block))
}

fn check(cfg: &Config, user: &str, user_id: &str, package: &str, sure: bool) -> Answer {
    let cookie = crate::engine::archived_cookie(user)
        .or_else(|| crate::device::cookie_values(cfg, &cfg.pad_code, &[package.to_string()]).remove(package));
    let a = ask(user_id, cookie.as_deref());
    with(|m| m.entry(key(user)).or_default().take(a, sure));
    a
}

/// The Recheck button. "" when Roblox gave an answer.
pub fn recheck(shared: &SharedRef, user: &str) -> String {
    let cfg = Config::load();
    let Some(a) = cfg.accounts.iter().find(|a| a.username.eq_ignore_ascii_case(user)) else {
        return "unknown account".into();
    };
    if check(&cfg, user, &a.user_id, a.package_or_default(), true) == Answer::Unknown {
        return "Roblox gave no clear answer. Try again in a moment.".into();
    }
    let text = match block(user) {
        None => format!("{user} can be used"),
        Some(b) => format!("{user} {}", b.sentence()),
    };
    log(shared, Level::Info, text);
    String::new()
}

/// Asks about every account now and then, more often while one can't get into
/// a game. Runs for as long as the app does.
pub fn watch(shared: SharedRef) {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        let cfg = Config::load();
        if !cfg.check_locked {
            with(HashMap::clear);
            continue;
        }
        let trouble: Vec<String> = lock(&shared)
            .accounts
            .iter()
            .filter(|rt| matches!(rt.status, Status::Error | Status::Offline | Status::Timeout | Status::Restarting | Status::Failed))
            .map(|rt| key(&rt.account.username))
            .collect();
        for a in &cfg.accounts {
            let k = key(&a.username);
            if a.user_id.trim().parse::<u64>().is_ok() && with(|m| m.entry(k.clone()).or_default().due(trouble.contains(&k))) {
                check(&cfg, &a.username, &a.user_id, a.package_or_default(), false);
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clear_answers_count() {
        assert_eq!(judge(Some(true), None), Answer::Blocked(Block::Locked));
        assert_eq!(judge(Some(true), Some(200)), Answer::Blocked(Block::Locked));
        assert_eq!(judge(Some(false), Some(403)), Answer::Blocked(Block::Locked));
        assert_eq!(judge(Some(false), Some(401)), Answer::Blocked(Block::Expired));
        assert_eq!(judge(Some(false), Some(200)), Answer::Fine);
        // No login found, no network, or Roblox has a bad day.
        for who in [None, Some(429), Some(500), Some(302)] {
            assert_eq!(judge(Some(false), who), Answer::Unknown);
            assert_eq!(judge(None, who), Answer::Unknown);
        }
    }

    #[test]
    fn one_refused_login_is_not_enough_and_a_good_one_clears() {
        let mut e = Entry::default();
        assert!(e.due(false));
        e.take(Answer::Blocked(Block::Expired), false);
        assert_eq!(e.block, None);
        e.take(Answer::Unknown, false);
        e.take(Answer::Blocked(Block::Expired), false);
        assert_eq!(e.block, Some(Block::Expired));
        e.take(Answer::Unknown, false);
        assert_eq!(e.block, Some(Block::Expired), "no answer changes nothing");
        e.take(Answer::Fine, false);
        assert_eq!((e.block, e.refused, e.due(true)), (None, 0, false));
        e.take(Answer::Blocked(Block::Locked), false);
        assert_eq!(e.block, Some(Block::Locked));
    }
}
