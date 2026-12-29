//! A random look for an account: skin, body shape and what it wears, only from
//! items it owns. The first look is saved and can be put back. The login goes
//! to roblox.com only, and a check for humans ends it: nothing here gets around one.
//!
//! Roblox has no public description of these requests any more; addresses,
//! fields and limits are as seen on 2026-12-29.
use crate::model::{Config, Level};
use crate::state::{SharedRef, log};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const ROBLOX: &str = "https://avatar.roblox.com";
/// Between two accounts, so Roblox is not flooded.
const PAUSE: Duration = Duration::from_secs(3);
const PAGES: usize = 10;

/// The natural ones of Roblox's `basicBodyColorsPalette`.
const SKINS: [&str; 10] = [
    "5A4C42", "7C5C46", "AF9483", "CC8E69", "EAB892", "564236", "694028", "BC9B5D", "C7AC78", "D7C59A",
];
/// Lowest and highest hundredth of each measure in Roblox's `avatar-rules`.
const HEIGHT: (u32, u32) = (90, 105);
const WIDTH: (u32, u32) = (70, 100);
const HEAD: (u32, u32) = (95, 100);
const SHARE: (u32, u32) = (0, 100);

// Asset types.
const SHIRT: u64 = 11;
const PANTS: u64 = 12;
const HAIR: u64 = 41;
const HEAD_WITH_FACE: u64 = 79;
/// T-shirt, hat, then face, neck, shoulder, front, back and waist accessory.
const EXTRAS: [u64; 8] = [2, 8, 42, 43, 44, 45, 46, 47];
/// Clothes that lie over the body: T-shirt, shirt, sweater.
const TOPS: [u64; 3] = [64, 65, 68];
/// Trousers, shorts, skirt.
const BOTTOMS: [u64; 3] = [66, 69, 72];
const JACKET: u64 = 67;

/// Clothes over the body need their place in the pile.
fn layer(kind: u64) -> Option<u32> {
    match kind {
        66 | 69 | 72 => Some(4),
        64 | 65 => Some(6),
        68 => Some(8),
        67 => Some(10),
        _ => None,
    }
}

fn changes(kind: u64) -> bool {
    matches!(kind, SHIRT | PANTS | HAIR | HEAD_WITH_FACE | JACKET)
        || EXTRAS.contains(&kind) || TOPS.contains(&kind) || BOTTOMS.contains(&kind)
}

/// Splitmix64, seeded by the system. Good enough for clothes.
struct Dice(u64);

impl Dice {
    fn new() -> Self {
        use std::hash::{BuildHasher, Hasher};
        Dice(std::collections::hash_map::RandomState::new().build_hasher().finish())
    }
    fn roll(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.roll(100) < percent
    }
    fn hundredths(&mut self, (low, high): (u32, u32)) -> u32 {
        low + self.roll((high - low + 1) as usize) as u32
    }
}

fn skin(d: &mut Dice) -> Value {
    let c = SKINS[d.roll(SKINS.len())];
    json!({ "headColor3": c, "torsoColor3": c, "rightArmColor3": c, "leftArmColor3": c, "rightLegColor3": c, "leftLegColor3": c })
}

fn body(d: &mut Dice) -> Value {
    let of = |n: u32| f64::from(n) / 100.0;
    let width = d.hundredths(WIDTH);
    json!({
        "height": of(d.hundredths(HEIGHT)), "width": of(width), "head": of(d.hundredths(HEAD)),
        // Roblox's own editor ties the depth to the width like this.
        "depth": f64::from(100 + width) / 200.0,
        "proportion": of(d.hundredths(SHARE)), "bodyType": of(d.hundredths(SHARE)),
    })
}

/// An item the account owns: number and asset type.
type Item = (u64, u64);

fn kind_of(asset: &Value) -> u64 {
    asset["assetType"]["id"].as_u64().unwrap_or(0)
}

/// What to wear. Everything that is not dressed anew (body parts, animations,
/// shoes, …) stays, and so does what there is no other choice for.
fn outfit(d: &mut Dice, now: &[Value], owned: &[Item]) -> Vec<Value> {
    let mut on: Vec<Value> = Vec::new();
    let mut done: Vec<u64> = Vec::new();
    let mut take = |d: &mut Dice, kinds: &[u64], percent: usize| -> bool {
        let pool: Vec<Item> = owned.iter().copied().filter(|(_, k)| kinds.contains(k)).collect();
        if pool.is_empty() {
            return false;
        }
        done.extend(kinds);
        if !d.chance(percent) {
            return false;
        }
        let (id, kind) = pool[d.roll(pool.len())];
        on.push(match layer(kind) {
            Some(order) => json!({ "id": id, "meta": { "order": order, "version": 1 } }),
            None => json!({ "id": id }),
        });
        true
    };
    let shirt = take(d, &[SHIRT], 100);
    let pants = take(d, &[PANTS], 100);
    take(d, &[HAIR], 100);
    take(d, &[HEAD_WITH_FACE], 100);
    take(d, &TOPS, if shirt { 50 } else { 100 });
    take(d, &BOTTOMS, if pants { 50 } else { 100 });
    take(d, &[JACKET], 35);
    for kind in EXTRAS {
        take(d, &[kind], 45);
    }
    let kept = now.iter().filter(|a| !changes(kind_of(a)) || !done.contains(&kind_of(a)));
    on.extend(kept.filter_map(plain));
    on
}

/// An item the way Roblox wants it back: number and, if it has one, its fit.
fn plain(asset: &Value) -> Option<Value> {
    let mut m = Map::new();
    m.insert("id".into(), json!(asset["id"].as_u64()?));
    if asset["meta"].is_object() {
        m.insert("meta".into(), asset["meta"].clone());
    }
    Some(Value::Object(m))
}

/// One account at Roblox.
struct Site<'a> {
    agent: ureq::Agent,
    base: &'a str,
    login: &'a str,
    token: String,
    rest: Duration,
}

impl<'a> Site<'a> {
    fn new(base: &'a str, login: &'a str) -> Self {
        Site { agent: crate::apis::agent(), base, login, token: String::new(), rest: Duration::from_secs(20) }
    }

    /// Without `body` it only asks.
    fn call(&mut self, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let (mut renewed, mut waited) = (false, false);
        loop {
            let url = format!("{}{path}", self.base);
            let cookie = format!(".ROBLOSECURITY={}", self.login);
            // The login must not follow a redirect to another address.
            let sent = match body {
                None => self.agent.get(url).header("Cookie", cookie)
                    .config().max_redirects(0).http_status_as_error(false).build().call(),
                Some(b) => self.agent.post(url).header("Cookie", cookie).header("X-CSRF-TOKEN", &self.token)
                    .config().max_redirects(0).http_status_as_error(false).build().send_json(b),
            };
            let mut r = sent.map_err(|e| format!("Roblox can't be reached: {e}"))?;
            let code = r.status().as_u16();
            let head = |name: &str| r.headers().get(name).and_then(|v| v.to_str().ok()).map(String::from);
            if head("rblx-challenge-id").is_some() {
                return Err("Roblox wants to check that a person is doing this. Change the avatar in Roblox yourself.".into());
            }
            if let (403, Some(token), false) = (code, head("x-csrf-token"), renewed) {
                // How Roblox hands out the token that every change needs.
                self.token = token;
                renewed = true;
                continue;
            }
            if code == 429 && !waited {
                waited = true;
                std::thread::sleep(self.rest);
                continue;
            }
            let text = r.body_mut().read_to_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            return match code {
                200..=299 => Ok(v),
                401 => Err("the login has expired, sign in again".into()),
                429 => Err("too many changes, Roblox wants a break. Try again in a few minutes.".into()),
                _ => {
                    let why = v["errors"][0]["message"].as_str().unwrap_or("no reason given");
                    Err(format!("Roblox refused ({code}): {}", why.chars().take(120).collect::<String>()))
                }
            };
        }
    }

    fn look(&mut self) -> Result<Value, String> {
        let v = self.call("/v2/avatar/avatar", None)?;
        let whole = v["scales"].is_object() && v["bodyColor3s"].is_object() && v["assets"].is_array();
        if whole { Ok(v) } else { Err("Roblox's answer about the avatar can't be read".into()) }
    }

    fn owned(&mut self) -> Result<Vec<Item>, String> {
        let mut items = Vec::new();
        let mut next = String::new();
        for _ in 0..PAGES {
            let v = self.call(&format!("/v1/avatar-inventory?sortOption=recentAdded&pageLimit=50{next}"), None)?;
            let list = v["avatarInventoryItems"].as_array().ok_or("Roblox's list of owned items can't be read")?;
            items.extend(list.iter().filter_map(|i| {
                let c = &i["itemCategory"];
                // 1 is an item, 2 a saved outfit.
                let item = c["itemType"].as_u64() == Some(1) || c["itemType"] == "Asset";
                let there = i["availabilityStatus"].as_str().is_none_or(|s| s == "Available");
                (item && there).then_some((i["itemId"].as_u64()?, c["itemSubType"].as_u64()?))
            }));
            match v["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() => next = format!("&pageToken={}", escaped(t)),
                _ => break,
            }
        }
        Ok(items)
    }

    /// Items Roblox does not accept are left out on a second try.
    fn wear(&mut self, assets: &[Value]) -> Result<(), String> {
        let path = "/v2/avatar/set-wearing-assets";
        let v = self.call(path, Some(&json!({ "assets": assets })))?;
        if v["success"] != false {
            return Ok(());
        }
        let bad: Vec<u64> = v["invalidAssetIds"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        let good: Vec<&Value> = assets.iter().filter(|a| a["id"].as_u64().is_none_or(|id| !bad.contains(&id))).collect();
        if good.len() < assets.len() && self.call(path, Some(&json!({ "assets": good })))?["success"] != false {
            return Ok(());
        }
        Err("Roblox did not accept the clothes".into())
    }

    fn set(&mut self, skin: &Value, body: &Value, assets: &[Value]) -> Result<(), String> {
        self.call("/v2/avatar/set-body-colors", Some(skin))?;
        self.call("/v1/avatar/set-scales", Some(body))?;
        self.wear(assets)
    }
}

fn escaped(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The looks from before the first change, by user id.
struct Saved(PathBuf);

impl Saved {
    fn read(&self) -> Result<Map<String, Value>, String> {
        match std::fs::read_to_string(&self.0) {
            Ok(t) => serde_json::from_str(&t).map_err(|_| "the file with the old avatars is damaged".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
            Err(e) => Err(format!("the old avatars can't be read: {e}")),
        }
    }
    fn write(&self, all: &Map<String, Value>) -> Result<(), String> {
        let new = self.0.with_extension("new");
        std::fs::write(&new, Value::Object(all.clone()).to_string())
            .and_then(|()| std::fs::rename(&new, &self.0))
            .map_err(|e| format!("the old avatar can't be saved: {e}"))
    }
}

/// Nothing is changed before everything is read and the old look is saved.
fn randomize(site: &mut Site, id: &str, saved: &Saved, d: &mut Dice) -> Result<(), String> {
    let now = site.look()?;
    let owned = site.owned()?;
    let worn = now["assets"].as_array().cloned().unwrap_or_default();
    let mut all = saved.read()?;
    if !all.contains_key(id) {
        let assets: Vec<Value> = worn.iter().filter_map(plain).collect();
        all.insert(id.into(), json!({ "scales": now["scales"], "bodyColor3s": now["bodyColor3s"], "assets": assets }));
        saved.write(&all)?;
    }
    let assets = outfit(d, &worn, &owned);
    site.set(&skin(d), &body(d), &assets)
}

fn put_back(site: &mut Site, id: &str, saved: &Saved) -> Result<(), String> {
    let mut all = saved.read()?;
    let old = all.get(id).cloned().ok_or("there is no old avatar, it was never changed here")?;
    site.set(&old["bodyColor3s"], &old["scales"], old["assets"].as_array().map_or(&[][..], Vec::as_slice))?;
    all.remove(id);
    saved.write(&all)
}

/// The buttons: a random avatar, or the old one `back`, for `user` or, if that
/// is empty, for every account. "" when all went well.
pub fn change(shared: &SharedRef, user: &str, back: bool) -> String {
    static ONE: Mutex<()> = Mutex::new(());
    let Ok(_one) = ONE.try_lock() else {
        return "another avatar is being changed, try again in a moment".into();
    };
    let cfg = Config::load();
    let saved = Saved(Path::new(&Config::data_dir()).join("avatars.json"));
    let mut accounts: Vec<_> = cfg.accounts.iter().filter(|a| user.is_empty() || a.username.eq_ignore_ascii_case(user)).collect();
    if user.is_empty() && back {
        match saved.read() {
            Ok(all) => accounts.retain(|a| all.contains_key(a.user_id.trim())),
            Err(e) => return e,
        }
        if accounts.is_empty() {
            return "there are no old avatars, none was changed here".into();
        }
    }
    if accounts.is_empty() {
        return if user.is_empty() { "no accounts" } else { "unknown account" }.into();
    }
    let mut failed = Vec::new();
    for (i, a) in accounts.iter().enumerate() {
        if i > 0 {
            std::thread::sleep(PAUSE);
        }
        let name = &a.username;
        let done = (|| {
            let id = a.user_id.trim();
            if id.parse::<u64>().is_err() {
                return Err("its user id is not known yet".to_string());
            }
            let pkg = a.package_or_default().to_string();
            let login = crate::engine::archived_cookie(name)
                .or_else(|| crate::device::cookie_values(&cfg, &cfg.pad_code, std::slice::from_ref(&pkg)).remove(&pkg))
                .ok_or("no login found in this client")?;
            let mut site = Site::new(ROBLOX, &login);
            if back { put_back(&mut site, id, &saved) } else { randomize(&mut site, id, &saved, &mut Dice::new()) }
        })();
        match done {
            Ok(()) => log(shared, Level::Ok, format!("{name}: {}", if back { "old avatar is back" } else { "new random avatar" })),
            Err(e) => {
                log(shared, Level::Error, format!("{name}: avatar not changed completely: {e}"));
                failed.push(if user.is_empty() { format!("{name}: {e}") } else { e });
            }
        }
    }
    failed.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::Arc;

    /// What the stand-in for Roblox knows and was told.
    #[derive(Default)]
    struct Fake {
        /// Path and body of every accepted change.
        changes: Vec<(String, Value)>,
        refuse_item: Option<u64>,
        busy: usize,
        challenge: bool,
        no_list: bool,
    }

    const LOGIN: &str = "secret";

    fn serve(fake: Fake) -> (String, Arc<Mutex<Fake>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let fake = Arc::new(Mutex::new(fake));
        let f = fake.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let (mut token, mut login, mut len, mut line) = (String::new(), String::new(), 0, String::new());
                while r.read_line(&mut line).unwrap() > 2 {
                    let (k, v) = line.trim().split_once(": ").unwrap_or((line.trim(), ""));
                    match k.to_ascii_lowercase().as_str() {
                        "x-csrf-token" => token = v.into(),
                        "cookie" => login = v.into(),
                        "content-length" => len = v.parse().unwrap(),
                        _ => {}
                    }
                    line.clear();
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                let mut p = first.split(' ');
                let (post, path) = (p.next() == Some("POST"), p.next().unwrap().to_string());
                let mut f = f.lock().unwrap();
                let (code, extra, out) = if login != format!(".ROBLOSECURITY={LOGIN}") {
                    (401, "", json!({}))
                } else if f.busy > 0 {
                    f.busy -= 1;
                    (429, "", json!({}))
                } else if post && f.challenge {
                    (403, "rblx-challenge-id: 1\r\nx-csrf-token: T\r\n", json!({}))
                } else if post && token != "T" {
                    (403, "x-csrf-token: T\r\n", json!({"errors":[{"message":"XSRF token invalid"}]}))
                } else if post {
                    let v: Value = serde_json::from_slice(&b).unwrap();
                    let bad = f.refuse_item.filter(|id| v["assets"].as_array().is_some_and(|a| a.iter().any(|x| x["id"] == *id)));
                    if bad.is_none() {
                        f.changes.push((path, v));
                    }
                    (200, "", json!({"success": bad.is_none(), "invalidAssetIds": bad.into_iter().collect::<Vec<_>>()}))
                } else if path.contains("pageToken=a%2Fb") {
                    (200, "", json!({"avatarInventoryItems": [item(3, 41)], "nextPageToken": null}))
                } else if path.starts_with("/v1/avatar-inventory") && !f.no_list {
                    let mut outfit = item(77, 1);
                    outfit["itemCategory"]["itemType"] = json!(2);
                    (200, "", json!({"avatarInventoryItems": [item(1, 11), item(2, 12), outfit], "nextPageToken": "a/b"}))
                } else if path == "/v2/avatar/avatar" {
                    (200, "", look())
                } else {
                    (500, "", json!({"errors":[{"message":"broken"}]}))
                };
                let out = out.to_string();
                write!(s, "HTTP/1.1 {code} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
            }
        });
        (base, fake)
    }

    fn item(id: u64, kind: u64) -> Value {
        json!({"itemId": id, "itemCategory": {"itemType": 1, "itemSubType": kind}, "availabilityStatus": "Available"})
    }

    fn look() -> Value {
        json!({
            "scales": {"height": 1.0, "width": 1.0, "head": 1.0, "depth": 1.0, "proportion": 0.0, "bodyType": 0.0},
            "playerAvatarType": "R15",
            "bodyColor3s": {"headColor3": "A3A2A5", "torsoColor3": "0D69AC"},
            "assets": [
                {"id": 90, "name": "old shirt", "assetType": {"id": 11, "name": "Shirt"}},
                {"id": 91, "name": "run", "assetType": {"id": 53, "name": "RunAnimation"}},
                {"id": 92, "name": "cap", "assetType": {"id": 8}, "meta": {"version": 1, "position": {"X": 0.1}}},
            ],
        })
    }

    fn file(name: &str) -> Saved {
        let p = std::env::temp_dir().join(format!("monke-avatar-{}-{name}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        Saved(p)
    }

    fn ids(v: &Value) -> Vec<u64> {
        v["assets"].as_array().unwrap().iter().map(|a| a["id"].as_u64().unwrap()).collect()
    }

    #[test]
    fn a_new_look_and_the_first_one_back() {
        let (base, fake) = serve(Fake::default());
        let saved = file("back");
        let mut site = Site::new(&base, LOGIN);
        for _ in 0..2 {
            randomize(&mut site, "5", &saved, &mut Dice::new()).unwrap();
        }
        {
            let f = fake.lock().unwrap();
            let paths: Vec<_> = f.changes.iter().map(|c| c.0.as_str()).collect();
            let three = ["/v2/avatar/set-body-colors", "/v1/avatar/set-scales", "/v2/avatar/set-wearing-assets"];
            assert_eq!(paths, [three, three].concat());
            // New shirt, trousers and hair (from the second page); animation and cap stay; no saved outfit.
            assert_eq!(ids(&f.changes[2].1), [1, 2, 3, 91, 92]);
        }
        put_back(&mut site, "5", &saved).unwrap();
        let f = fake.lock().unwrap();
        let (skin, body, wear) = (&f.changes[6].1, &f.changes[7].1, &f.changes[8].1);
        assert_eq!((skin, body), (&look()["bodyColor3s"], &look()["scales"]));
        assert_eq!(ids(wear), [90, 91, 92]);
        assert_eq!(wear["assets"][2]["meta"], look()["assets"][2]["meta"], "how it was fitted comes back too");
        drop(f);
        assert!(put_back(&mut site, "5", &saved).unwrap_err().contains("no old avatar"));
        let _ = std::fs::remove_file(&saved.0);
    }

    #[test]
    fn nothing_changes_unless_all_is_read_and_saved() {
        let (base, fake) = serve(Fake { no_list: true, ..Default::default() });
        let saved = file("none");
        let e = randomize(&mut Site::new(&base, LOGIN), "5", &saved, &mut Dice(1)).unwrap_err();
        assert_eq!(e, "Roblox refused (500): broken");
        assert!(!saved.0.exists());
        fake.lock().unwrap().no_list = false;
        std::fs::write(&saved.0, "{ cut").unwrap();
        assert!(randomize(&mut Site::new(&base, LOGIN), "5", &saved, &mut Dice(1)).unwrap_err().contains("damaged"));
        assert_eq!(std::fs::read_to_string(&saved.0).unwrap(), "{ cut", "it may still be repaired");
        assert!(fake.lock().unwrap().changes.is_empty());
        let _ = std::fs::remove_file(&saved.0);
    }

    #[test]
    fn refusals_are_told_apart() {
        let saved = file("refuse");
        let go = |fake: Fake, login: &str| {
            let (base, f) = serve(fake);
            let mut site = Site::new(&base, login);
            site.rest = Duration::ZERO;
            let r = randomize(&mut site, "5", &saved, &mut Dice(3));
            let n = f.lock().unwrap().changes.len();
            (r, n)
        };
        assert!(go(Fake::default(), "old").0.unwrap_err().contains("expired"));
        let (r, n) = go(Fake { challenge: true, ..Default::default() }, LOGIN);
        assert!(r.unwrap_err().contains("person"));
        assert_eq!(n, 0);
        assert_eq!(go(Fake { busy: 1, ..Default::default() }, LOGIN), (Ok(()), 3));
        assert!(go(Fake { busy: 2, ..Default::default() }, LOGIN).0.unwrap_err().contains("break"));
        // An item Roblox does not accept is left out, the rest is worn.
        let (base, f) = serve(Fake { refuse_item: Some(2), ..Default::default() });
        randomize(&mut Site::new(&base, LOGIN), "5", &saved, &mut Dice(3)).unwrap();
        assert_eq!(ids(&f.lock().unwrap().changes[2].1), [1, 3, 91, 92]);
        let _ = std::fs::remove_file(&saved.0);
    }

    #[test]
    fn looks_stay_within_roblox_s_limits() {
        let owned: Vec<Item> = [2, 8, 11, 12, 41, 42, 43, 44, 45, 46, 47, 64, 65, 66, 67, 68, 69, 70, 71, 72, 79, 53, 27]
            .iter().flat_map(|k| (0..4).map(move |n| (k * 100 + n, *k))).collect();
        let now = look()["assets"].as_array().unwrap().clone();
        let mut seen = std::collections::HashSet::new();
        for seed in 0..3000 {
            let d = &mut Dice(seed);
            let b = body(d);
            for (k, low, high) in [("height", 0.9, 1.05), ("width", 0.7, 1.0), ("head", 0.95, 1.0), ("depth", 0.85, 1.0), ("proportion", 0.0, 1.0), ("bodyType", 0.0, 1.0)] {
                assert!((low..=high).contains(&b[k].as_f64().unwrap()), "{k} {b}");
            }
            let wear = outfit(d, &now, &owned);
            let new: Vec<u64> = wear.iter().map(|a| a["id"].as_u64().unwrap()).filter(|id| *id >= 200).map(|id| id / 100).collect();
            assert!([11, 12, 41, 79].iter().all(|k| new.contains(k)), "never undressed: {new:?}");
            let mut one = new.clone();
            one.sort_unstable();
            one.dedup();
            assert_eq!(one.len(), new.len(), "one of each kind");
            assert!(new.iter().filter(|k| TOPS.contains(k)).count() <= 1 && new.iter().filter(|k| BOTTOMS.contains(k)).count() <= 1);
            assert!(!new.iter().any(|k| [70, 71, 53, 27].contains(k)), "shoes, animations and body parts are left alone");
            assert!(wear.iter().any(|a| a["id"] == 91) && !wear.iter().any(|a| a["id"] == 90));
            for a in &wear {
                let k = a["id"].as_u64().unwrap() / 100;
                assert_eq!(a["meta"]["order"].is_u64(), (64..=72).contains(&k), "{a}");
            }
            seen.insert(format!("{}{b}{wear:?}", skin(d)));
        }
        assert!(seen.len() > 2990, "{}", seen.len());
        // Owns nothing: what it wears stays on.
        assert_eq!(outfit(&mut Dice(1), &now, &[]).len(), now.len());
    }
}
