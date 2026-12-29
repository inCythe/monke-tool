//! Roblox user lookups and the Discord webhook, sent from the device itself.
//!
//! The engine runs inside the Monke app (LocalShell on Android), so every
//! webhook request is a direct HTTPS call from the phone to Discord - no
//! VSPhone API and no desktop proxy involved.

use serde_json::{json, Value};
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MonkeTool/0.4";
/// The state colours of the app and the dashboard (`Theme.kt`, `style.css`).
const GREEN: u32 = 0x35_C2_7E;
const AMBER: u32 = 0xF0_8C_2E;
const RED: u32 = 0xFF_6B_6B;
const GREY: u32 = 0x8B_93_A1;

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .new_agent()
}

/// Fill the missing half of an identity (look up username from user id).
pub fn username_from_id(agent: &ureq::Agent, user_id: &str) -> Result<String, String> {
    let mut resp = agent
        .get(format!("https://users.roblox.com/v1/users/{user_id}"))
        .header("User-Agent", UA)
        .call()
        .map_err(|e| format!("user lookup failed: {e}"))?;
    let value: Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("user lookup response invalid: {e}"))?;
    value
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "user lookup had no name".to_string())
}

pub fn id_from_username(agent: &ureq::Agent, name: &str) -> Result<String, String> {
    let mut resp = agent
        .post("https://users.roblox.com/v1/usernames/users")
        .header("Content-Type", "application/json")
        .header("User-Agent", UA)
        .send_json(json!({
            "usernames": [name],
            "excludeBannedUsers": false
        }))
        .map_err(|e| format!("username lookup failed: {e}"))?;
    let value: Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("username lookup response invalid: {e}"))?;
    value
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|a| a.first())
        .and_then(|u| u.get("id"))
        .and_then(|i| i.as_i64())
        .map(|i| i.to_string())
        .ok_or_else(|| format!("no user named {name}"))
}

/// How one account is doing. Shown as a coloured dot: phones do not render the
/// ANSI colours of code blocks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    fn dot(self) -> &'static str {
        match self {
            Tone::Good => "🟢",
            Tone::Warn => "🟠",
            Tone::Bad => "🔴",
            Tone::Muted => "⚪",
        }
    }
    fn color(self) -> u32 {
        match self {
            Tone::Good => GREEN,
            Tone::Warn => AMBER,
            Tone::Bad => RED,
            Tone::Muted => GREY,
        }
    }
}

/// One account line in the live status message.
#[derive(Clone, Debug)]
pub struct StatusRow {
    pub name: String,
    pub state: String,
    pub tone: Tone,
    /// When this game session began, epoch seconds.
    pub since: Option<i64>,
}

/// Phone numbers shown in the device block.
#[derive(Clone, Debug, Default)]
pub struct DeviceStats {
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub disk_used_gb: f32,
    pub disk_total_gb: f32,
    pub temp_c: f32,
    /// When monitoring began, epoch seconds.
    pub started: i64,
    /// When this message is made, epoch seconds.
    pub now: i64,
}

fn code_block(lines: &[String]) -> String {
    format!("```\n{}\n```", lines.join("\n").replace('`', "'"))
}

fn short_time(secs: i64) -> String {
    let m = secs.max(0) / 60;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m}m")
    }
}

/// One line per account: dot, name, state, time in the game.
pub fn accounts_text(rows: &[StatusRow], now: i64) -> String {
    if rows.is_empty() {
        return code_block(&["No accounts set up yet".into()]);
    }
    let width = |f: fn(&StatusRow) -> &str| rows.iter().map(|r| f(r).chars().count()).max().unwrap_or(0);
    let (name_w, state_w) = (width(|r| &r.name), width(|r| &r.state));
    let lines: Vec<String> = rows
        .iter()
        .map(|r| {
            let time = match r.since {
                Some(t) if r.tone == Tone::Good => short_time(now - t),
                _ => String::new(),
            };
            format!("{} {:name_w$}  {:state_w$}  {time}", r.tone.dot(), r.name, r.state)
                .trim_end()
                .to_string()
        })
        .collect();
    code_block(&lines)
}

/// Both glyphs come from the same font on every platform. Block shades
/// (`█░`) do not: Discord on Windows draws them at different heights.
fn meter(pct: f32) -> String {
    let full = (pct.clamp(0.0, 100.0) / 12.5).round() as usize;
    format!("{}{} {pct:>3.0}%", "▰".repeat(full), "▱".repeat(8 - full))
}

/// CPU, memory and storage with a bar each.
fn device_text(d: &DeviceStats) -> String {
    if d.ram_total_gb <= 0.0 {
        return code_block(&["Reading the phone…".into()]);
    }
    let disk_pct = if d.disk_total_gb > 0.0 { d.disk_used_gb / d.disk_total_gb * 100.0 } else { 0.0 };
    let temp = if d.temp_c > 0.0 { format!("  {:.0} °C", d.temp_c) } else { String::new() };
    code_block(&[
        format!("CPU  {}{temp}", meter(d.cpu_pct)),
        format!("RAM  {}  {:.1}/{:.1} GB", meter(d.ram_pct), d.ram_used_gb, d.ram_total_gb),
        format!("Disk {}  {:.0}/{:.0} GB", meter(disk_pct), d.disk_used_gb, d.disk_total_gb),
    ])
}

/// The start place as a link. A private server link holds its access code, so
/// that one is only named.
fn place_text(place: &str) -> Option<String> {
    let place = place.trim();
    if place.is_empty() {
        None
    } else if place.chars().all(|c| c.is_ascii_digit()) {
        Some(format!("[Place {place}](https://www.roblox.com/games/{place})"))
    } else {
        Some("Private server".into())
    }
}

pub struct Embed {
    /// Text above the box. Discord's search is sure to find words in here.
    pub content: String,
    pub title: String,
    pub description: String,
    pub color: u32,
    pub footer: String,
    pub png: bool,
}

impl Embed {
    pub fn to_json(&self) -> Value {
        let mut embed = json!({
            "title": self.title.chars().take(256).collect::<String>(),
            "description": self.description.chars().take(4000).collect::<String>(),
            "color": self.color,
            "footer": { "text": self.footer },
            "timestamp": iso_utc_now(),
        });
        if self.png {
            embed["image"] = json!({ "url": "attachment://screen.png" });
        }
        embed
    }
}

fn iso_utc_now() -> String {
    // Discord wants seconds precision; date math via UNIX_EPOCH.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Which sections the webhook embed contains (config toggles).
#[derive(Clone, Copy, Debug)]
pub struct EmbedOptions {
    pub accounts: bool,
    pub device: bool,
}

impl Default for EmbedOptions {
    fn default() -> Self {
        Self {
            accounts: true,
            device: true,
        }
    }
}

/// Live status message. `headline` replaces the counter in the title (event
/// posts), `note` adds a first description line, `force_tone` fixes the colour.
#[allow(clippy::too_many_arguments)]
pub fn status_embed(
    device: &str,
    place: &str,
    rows: &[StatusRow],
    stats: &DeviceStats,
    opts: &EmbedOptions,
    headline: Option<&str>,
    note: Option<&str>,
    force_tone: Option<Tone>,
) -> Embed {
    let has = |t: Tone| rows.iter().any(|r| r.tone == t);
    let tone = force_tone.unwrap_or(if has(Tone::Bad) {
        Tone::Bad
    } else if has(Tone::Warn) {
        Tone::Warn
    } else if has(Tone::Good) {
        Tone::Good
    } else {
        Tone::Muted
    });
    let in_game = rows.iter().filter(|r| r.tone == Tone::Good).count();
    let title = match headline {
        Some(h) => h.to_string(),
        None => format!(
            "{in_game} of {} {} in game",
            rows.len(),
            if rows.len() == 1 { "account" } else { "accounts" }
        ),
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(note) = note.filter(|n| !n.is_empty()) {
        parts.push(note.to_string());
    }
    if opts.accounts {
        parts.push(format!("**Accounts**\n{}", accounts_text(rows, stats.now)));
    }
    if opts.device {
        parts.push(format!("**Phone**\n{}", device_text(stats)));
    }
    let mut facts: Vec<String> = Vec::new();
    facts.extend(place_text(place));
    if stats.started > 0 {
        facts.push(format!("monitoring since <t:{}:R>", stats.started));
    }
    if stats.now > 0 {
        facts.push(format!("updated <t:{}:R>", stats.now));
    }
    if !facts.is_empty() {
        parts.push(format!("-# {}", facts.join(", ")));
    }
    let version = env!("CARGO_PKG_VERSION");
    Embed {
        content: String::new(),
        title,
        description: parts.join("\n"),
        color: tone.color(),
        footer: if device.is_empty() {
            format!("Monke {version}")
        } else {
            format!("{device}, Monke {version}")
        },
        png: false,
    }
}

/// The message that carries `accounts.txt`: `tag` to search for, the names in the box.
/// Discord shows the file itself below the box; it can't be put inside.
pub fn accounts_embed(tag: &str, note: &str, names: &[String], cookies: bool, footer: String) -> Embed {
    const SHOWN: usize = 60;
    let mut lines: Vec<String> = names.iter().take(SHOWN).cloned().collect();
    if names.len() > SHOWN {
        lines.push(format!("and {} more", names.len() - SHOWN));
    }
    let count = format!("{} {}", names.len(), if names.len() == 1 { "account" } else { "accounts" });
    let with = if cookies { "with login cookies" } else { "without login cookies" };
    let note = if note.is_empty() { String::new() } else { format!(" {note}") };
    Embed {
        content: tag.trim().chars().take(100).collect(),
        title: "Account file".into(),
        description: format!("{count}, {with}.{note}\n{}", code_block(&lines)),
        color: GREY,
        footer,
        png: false,
    }
}

/// Monitoring started or stopped.
pub fn notice_embed(title: &str, text: &str, tone: Tone, footer: String) -> Embed {
    Embed { content: String::new(), title: title.into(), description: text.into(), color: tone.color(), footer, png: false }
}

/// "1h 06m"
pub fn duration_text(secs: i64) -> String {
    short_time(secs)
}

fn multipart(payload: &str, files: &[(&str, &[u8])]) -> (Vec<u8>, String) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let boundary = format!("monke{nanos:x}");
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\n\
             Content-Type: application/json\r\n\r\n{payload}\r\n",
            b = boundary,
            payload = payload
        )
        .as_bytes(),
    );
    for (i, (name, bytes)) in files.iter().enumerate() {
        let mime = if name.ends_with(".png") {
            "image/png"
        } else {
            "text/plain"
        };
        body.extend_from_slice(
            format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"files[{i}]\"; \
                 filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n",
                b = boundary,
                i = i,
                name = name,
                mime = mime
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

fn payload_json(embed: &Embed, ping: Option<&str>, files: &[(&str, &[u8])]) -> String {
    let mut payload = json!({
        "username": "Monke Tool",
        "content": embed.content,
        "embeds": [embed.to_json()],
        "allowed_mentions": { "parse": [] },
    });
    if let Some(user) = ping.filter(|u| !u.trim().is_empty()) {
        let first = embed.description.lines().next().unwrap_or("");
        payload["content"] = json!(format!("<@{user}> **{}** {first}", embed.title));
        payload["allowed_mentions"] = json!({ "users": [user] });
    }
    if !files.is_empty() {
        let list: Vec<Value> = files
            .iter()
            .enumerate()
            .map(|(i, (name, _))| json!({ "id": i, "filename": name }))
            .collect();
        payload["attachments"] = json!(list);
    }
    payload.to_string()
}

/// Result of a webhook call: the message id on POST, `None` on PATCH, and
/// `Ok(EditGone)` when the message to edit no longer exists.
pub enum Sent {
    Message(String),
    Edited,
    Gone,
}

/// POST a new message, or PATCH `message_id` when given. `files` are attached
/// (e.g. `screen.png`, `accounts.txt`); the embed image is only rendered when
/// the caller set `embed.png = true` and a `screen.png` is in `files`.
pub fn send(
    agent: &ureq::Agent,
    url: &str,
    embed: &Embed,
    files: &[(&str, &[u8])],
    message_id: Option<&str>,
    ping: Option<&str>,
) -> Result<Sent, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("no webhook url".into());
    }
    let payload = payload_json(embed, ping, files);
    let (body, content_type) = if files.is_empty() {
        (payload.into_bytes(), "application/json".to_string())
    } else {
        multipart(&payload, files)
    };
    let base = url.split('?').next().unwrap_or(url);
    let request = match message_id {
        Some(id) => agent
            .patch(format!("{base}/messages/{id}"))
            .header("Content-Type", &content_type)
            .header("User-Agent", UA),
        None => agent
            .post(format!("{url}?wait=true"))
            .header("Content-Type", &content_type)
            .header("User-Agent", UA),
    };
    match request.send(body) {
        Ok(mut resp) => {
            if message_id.is_some() {
                return Ok(Sent::Edited);
            }
            let value: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
            let id = value
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if id.is_empty() {
                Ok(Sent::Edited)
            } else {
                Ok(Sent::Message(id))
            }
        }
        Err(ureq::Error::StatusCode(404)) if message_id.is_some() => Ok(Sent::Gone),
        // Its text has the address in it, and that is a password.
        Err(ureq::Error::BadUri(_)) => Err("webhook failed: the webhook address is not valid".into()),
        Err(e) => Err(format!("webhook failed: {e}")),
    }
}

/// ISO-8601 UTC stamp for `secs` since the Unix epoch (for the accounts file).
pub fn iso_from_epoch(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accounts_message_can_be_searched_for() {
        let names: Vec<String> = (0..200).map(|n| format!("SomeLongAccountName{n}")).collect();
        let embed = accounts_embed(" monke-accounts ", "2 new.", &names, true, "Phone".into());
        let sent: Value = serde_json::from_str(&payload_json(&embed, None, &[("accounts.txt", b"x")])).unwrap();
        assert_eq!(sent["content"], "monke-accounts");
        assert_eq!(sent["allowed_mentions"]["parse"], json!([]), "the word can't ping anyone");
        let text = sent["embeds"][0]["description"].as_str().unwrap();
        assert!(text.starts_with("200 accounts, with login cookies. 2 new.\n") && text.contains("SomeLongAccountName0\n"), "{text}");
        assert!(text.ends_with("and 140 more\n```") && text.len() < 4000, "{text}");
        let none = accounts_embed("", "", &names[..1], false, String::new());
        assert!(none.content.is_empty() && none.description.starts_with("1 account, without login cookies.\n"));
    }

    fn rows() -> Vec<StatusRow> {
        vec![
            StatusRow {
                name: "Aster_Xx110".into(),
                state: "In game".into(),
                tone: Tone::Good,
                since: Some(1_700_000_000),
            },
            StatusRow {
                name: "AsterXx120".into(),
                state: "Teleporting".into(),
                tone: Tone::Warn,
                since: Some(1_700_000_000),
            },
        ]
    }

    fn embed_of(place: &str, opts: EmbedOptions, headline: Option<&str>) -> Embed {
        let stats = DeviceStats {
            cpu_pct: 27.0,
            ram_pct: 63.0,
            ram_used_gb: 3.5,
            ram_total_gb: 5.5,
            disk_used_gb: 28.0,
            disk_total_gb: 56.0,
            temp_c: 41.0,
            started: 1_700_000_000,
            now: 1_700_003_900,
            ..Default::default()
        };
        status_embed("Astral-5", place, &rows(), &stats, &opts, headline, None, None)
    }

    #[test]
    fn accounts_line_up_in_a_code_block() {
        assert_eq!(
            accounts_text(&rows(), 1_700_003_900),
            "```\n🟢 Aster_Xx110  In game      1h 05m\n🟠 AsterXx120   Teleporting\n```"
        );
        assert!(accounts_text(&[], 0).contains("No accounts set up yet"));
    }

    #[test]
    fn phone_block_has_one_bar_per_number_and_never_shows_unread_zeros() {
        let d = DeviceStats {
            cpu_pct: 75.0,
            ram_pct: 92.0,
            ram_used_gb: 5.0,
            ram_total_gb: 5.5,
            disk_used_gb: 27.0,
            disk_total_gb: 51.0,
            temp_c: 60.0,
            ..Default::default()
        };
        assert_eq!(
            device_text(&d),
            "```\nCPU  ▰▰▰▰▰▰▱▱  75%  60 °C\nRAM  ▰▰▰▰▰▰▰▱  92%  5.0/5.5 GB\nDisk ▰▰▰▰▱▱▱▱  53%  27/51 GB\n```"
        );
        assert!(device_text(&DeviceStats::default()).contains("Reading the phone"));
    }

    #[test]
    fn status_embed_counts_players_and_shows_the_phone() {
        let e = embed_of("8349889591", EmbedOptions::default(), None);
        assert_eq!(e.title, "1 of 2 accounts in game");
        assert_eq!(e.color, AMBER);
        assert!(e.description.contains("[Place 8349889591](https://www.roblox.com/games/8349889591)"));
        assert!(e.description.contains("**Phone**\n```\nCPU  ▰▰"));
        assert!(e.description.contains("updated <t:1700003900:R>"));
        assert!(e.footer.starts_with("Astral-5, Monke "));
    }

    #[test]
    fn private_server_code_stays_out_of_the_message() {
        let link = "https://www.roblox.com/games/1/x?privateServerLinkCode=SECRET";
        let e = embed_of(link, EmbedOptions::default(), None);
        assert!(e.description.contains("Private server"));
        assert!(!e.to_json().to_string().contains("SECRET"));
    }

    #[test]
    fn event_headline_and_section_toggles() {
        let opts = EmbedOptions { accounts: false, device: false };
        let e = embed_of("1", opts, Some("Rejoining AsterXx110"));
        assert_eq!(e.title, "Rejoining AsterXx110");
        assert!(!e.description.contains("```"));
        assert!(!e.description.contains("AsterXx120"));
    }

    #[test]
    fn payload_mentions_only_when_ping_given() {
        let embed = status_embed(
            "Astral-5",
            "1",
            &[],
            &DeviceStats::default(),
            &EmbedOptions::default(),
            Some("Banned · AsterXx110"),
            Some("**AsterXx110** was banned from the experience."),
            Some(Tone::Bad),
        );
        let none: Vec<(&str, &[u8])> = Vec::new();
        let plain: Value = serde_json::from_str(&payload_json(&embed, None, &none)).unwrap();
        assert_eq!(plain["allowed_mentions"]["parse"], json!([]));
        assert_eq!(plain["content"], "");
        let pinged: Value =
            serde_json::from_str(&payload_json(&embed, Some("42"), &none)).unwrap();
        assert!(pinged["content"].as_str().unwrap().starts_with("<@42>"));
        assert_eq!(pinged["allowed_mentions"]["users"], json!(["42"]));
    }

    #[test]
    fn multipart_carries_text_file_attachment() {
        let files: Vec<(&str, &[u8])> = vec![("accounts.txt", b"cookie: _|WARNING")];
        let (body, ctype) = multipart("{\"a\":1}", &files);
        assert!(ctype.starts_with("multipart/form-data; boundary="));
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("filename=\"accounts.txt\""));
        assert!(text.contains("text/plain"));
        assert!(text.contains("cookie: _|WARNING"));
    }

    #[test]
    fn payload_lists_attachments() {
        let embed = status_embed(
            "Astral-5",
            "1",
            &rows(),
            &DeviceStats::default(),
            &EmbedOptions::default(),
            None,
            None,
            None,
        );
        let files: Vec<(&str, &[u8])> = vec![("accounts.txt", b"x")];
        let payload: Value =
            serde_json::from_str(&payload_json(&embed, None, &files)).unwrap();
        assert_eq!(payload["attachments"][0]["filename"], "accounts.txt");
    }

    #[test]
    fn iso_epoch_formats_utc() {
        assert_eq!(iso_from_epoch(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_epoch(1_700_000_000), "2023-11-14T22:13:20Z");
    }
}
