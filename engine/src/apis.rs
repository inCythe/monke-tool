//! Roblox user lookups and the Discord webhook, sent from the device itself.
//!
//! The engine runs inside the Monke app (LocalShell on Android), so every
//! webhook request is a direct HTTPS call from the phone to Discord - no
//! VSPhone API and no desktop proxy involved.

use serde_json::{json, Value};
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MonkeTool/0.4";
const GREEN: u32 = 0x2E_CC_71;
const AMBER: u32 = 0xF5_A6_23;
const RED: u32 = 0xE7_4C_3C;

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

/// ANSI colour of one account state (green / amber / red / grey).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    fn code(self) -> &'static str {
        match self {
            Tone::Good => "32",
            Tone::Warn => "33",
            Tone::Bad => "31",
            Tone::Muted => "90",
        }
    }
    fn color(self) -> u32 {
        match self {
            Tone::Good => GREEN,
            Tone::Warn => AMBER,
            Tone::Bad | Tone::Muted => RED,
        }
    }
}

/// One account line in the live status message.
#[derive(Clone, Debug)]
pub struct StatusRow {
    pub name: String,
    pub state: String,
    pub tone: Tone,
    pub session: String,
}

/// Phone numbers shown in the device block.
#[derive(Clone, Debug, Default)]
pub struct DeviceStats {
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub swap_used_gb: f32,
    pub swap_total_gb: f32,
    pub disk_used_gb: f32,
    pub disk_total_gb: f32,
    pub temp_c: f32,
    pub uptime: String,
}

fn ansi(code: &str, text: &str) -> String {
    format!("\u{1b}[0;{code}m{text}\u{1b}[0m")
}

/// Accounts block: colour only on the state word, columns aligned.
pub fn accounts_block(rows: &[StatusRow]) -> String {
    let mut out = String::from("```ansi\n");
    for row in rows {
        let name: String = row.name.chars().take(14).collect();
        let state = ansi(row.tone.code(), &row.state);
        let pad = 13usize.saturating_sub(row.state.chars().count());
        out.push_str(&format!(
            "{name:<14}{state}{:pad$} {}\n",
            "",
            row.session,
            pad = pad
        ));
    }
    out.push_str("```");
    out
}

/// Device block: one colour per phone value, grey labels.
pub fn device_block(d: &DeviceStats) -> String {
    let label = |l: &str| ansi("90", l);
    let mut out = String::from("```ansi\n");
    out.push_str(&format!(
        "{}        {}\n",
        label("CPU"),
        ansi("32", &format!("{:.0}%", d.cpu_pct))
    ));
    out.push_str(&format!(
        "{}        {}  ({:.1} / {:.1} GB)\n",
        label("RAM"),
        ansi("36", &format!("{:.0}%", d.ram_pct)),
        d.ram_used_gb,
        d.ram_total_gb
    ));
    out.push_str(&format!(
        "{}       {}\n",
        label("Swap"),
        ansi("35", &format!("{:.1} / {:.1} GB", d.swap_used_gb, d.swap_total_gb))
    ));
    out.push_str(&format!(
        "{}       {}\n",
        label("Disk"),
        ansi("33", &format!("{:.1} / {:.1} GB", d.disk_used_gb, d.disk_total_gb))
    ));
    out.push_str(&format!(
        "{}       {}\n",
        label("Temp"),
        ansi("31", &format!("{:.0}°C", d.temp_c))
    ));
    out.push_str(&format!("{}     {}\n", label("Uptime"), ansi("37", &d.uptime)));
    out.push_str("```");
    out
}

pub struct Embed {
    pub title: String,
    pub description: String,
    pub color: u32,
    pub fields: Vec<(String, String, bool)>,
    pub footer: String,
    pub png: bool,
}

impl Embed {
    pub fn to_json(&self) -> Value {
        let fields: Vec<Value> = self
            .fields
            .iter()
            .map(|(name, value, inline)| {
                json!({ "name": name, "value": value, "inline": inline })
            })
            .collect();
        let mut embed = json!({
            "title": self.title.chars().take(256).collect::<String>(),
            "description": self.description.chars().take(500).collect::<String>(),
            "color": self.color,
            "fields": fields,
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

/// Live status message. `headline` replaces the online counter in the title
/// (event posts), `note` adds a first description line, `force_tone` fixes the
/// embed colour. Text uses sentence case ("Place ...").
pub fn status_embed(
    device: &str,
    place: &str,
    online: usize,
    rows: &[StatusRow],
    stats: &DeviceStats,
    opts: &EmbedOptions,
    headline: Option<&str>,
    note: Option<&str>,
    force_tone: Option<Tone>,
) -> Embed {
    let worst = force_tone
        .or_else(|| {
            rows.iter()
                .map(|r| r.tone)
                .max_by_key(|t| match t {
                    Tone::Bad => 2,
                    Tone::Warn => 1,
                    Tone::Muted | Tone::Good => 0,
                })
        })
        .unwrap_or(Tone::Good);
    let place_text = if place.is_empty() { "-" } else { place };
    let line = format!("Place `{place_text}` · up {}", stats.uptime);
    let description = match note {
        Some(note) if !note.is_empty() => format!("{note}
{line}"),
        _ => line,
    };
    let mut fields: Vec<(String, String, bool)> = Vec::new();
    if opts.accounts {
        fields.push(("Accounts".to_string(), accounts_block(rows), false));
    }
    if opts.device {
        fields.push(("Device".to_string(), device_block(stats), false));
    }
    let title = match headline {
        Some(h) => format!("{device} · {h}"),
        None => format!("{device} · {online}/{} online", rows.len()),
    };
    Embed {
        title,
        description,
        color: worst.color(),
        fields,
        footer: format!("Monke Tool v0.4 · {device}"),
        png: false,
    }
}

pub fn color_for(tone: Tone) -> u32 {
    tone.color()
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
        "content": "",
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

    fn rows() -> Vec<StatusRow> {
        vec![
            StatusRow {
                name: "AsterXx110".into(),
                state: "In game".into(),
                tone: Tone::Good,
                session: "12m 04s".into(),
            },
            StatusRow {
                name: "AsterXx120".into(),
                state: "Teleporting".into(),
                tone: Tone::Warn,
                session: "00m 12s".into(),
            },
        ]
    }

    #[test]
    fn accounts_block_colors_only_the_state() {
        let block = accounts_block(&rows());
        assert!(block.starts_with("```ansi\n"));
        assert!(block.contains("AsterXx110    \u{1b}[0;32mIn game\u{1b}[0m"));
        assert!(block.contains("\u{1b}[0;33mTeleporting\u{1b}[0m"));
        assert!(!block.contains("exec"));
        assert!(!block.contains("place 8"));
    }

    #[test]
    fn device_block_has_columns_and_no_net_or_battery() {
        let stats = DeviceStats {
            cpu_pct: 27.0,
            ram_pct: 41.0,
            ram_used_gb: 2.3,
            ram_total_gb: 5.6,
            swap_used_gb: 0.4,
            swap_total_gb: 2.0,
            disk_used_gb: 34.8,
            disk_total_gb: 55.9,
            temp_c: 41.0,
            uptime: "14h 22m".into(),
        };
        let block = device_block(&stats);
        assert!(block.contains("\u{1b}[0;32m27%\u{1b}[0m"));
        assert!(block.contains("\u{1b}[0;36m41%\u{1b}[0m"));
        assert!(!block.contains("Net"));
        assert!(!block.contains("Battery"));
        assert!(!block.contains("Clients"));
        assert!(!block.contains("Load"));
    }

    #[test]
    fn status_embed_has_accounts_and_device() {
        let stats = DeviceStats {
            uptime: "14h 22m".into(),
            ..Default::default()
        };
        let embed = status_embed(
            "Astral-5",
            "8349889591",
            2,
            &rows(),
            &stats,
            &EmbedOptions::default(),
            None,
            None,
            None,
        );
        assert_eq!(embed.title, "Astral-5 · 2/2 online");
        assert_eq!(embed.fields.len(), 2);
        assert_eq!(embed.fields[0].0, "Accounts");
        assert_eq!(embed.fields[1].0, "Device");
        assert!(embed
            .description
            .contains("Place `8349889591` · up 14h 22m"));
    }

    #[test]
    fn event_headline_and_section_toggles() {
        let opts = EmbedOptions {
            accounts: true,
            device: false,
        };
        let embed = status_embed(
            "Astral-5",
            "8349889591",
            1,
            &rows(),
            &DeviceStats::default(),
            &opts,
            Some("Rejoining · AsterXx110"),
            Some("**AsterXx110** is offline — rejoining."),
            Some(Tone::Warn),
        );
        assert_eq!(embed.title, "Astral-5 · Rejoining · AsterXx110");
        assert!(embed
            .description
            .starts_with("**AsterXx110** is offline — rejoining.\nPlace `"));
        assert_eq!(embed.fields.len(), 1);
        assert_eq!(embed.fields[0].0, "Accounts");
        assert_eq!(embed.color, AMBER);
    }

    #[test]
    fn payload_mentions_only_when_ping_given() {
        let embed = status_embed(
            "Astral-5",
            "1",
            0,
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
            1,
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
