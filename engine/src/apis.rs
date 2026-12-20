//! Roblox presence lookups and Discord webhook notifications.
//!
//! Roblox web APIs are no longer used to decide whether an account is playing:
//! presence requires a signed-in session and answers `403 code 4`. That job now
//! belongs to `device::client_states`, which reads the client on the device.
//!
//! This module keeps the small amount of HTTP the app still needs:
//! - a shared `ureq` agent,
//! - `Presence`, the value type the engine passes around for account state,
//! - the Discord webhook,
//! - username/user-id lookups used by auto-setup (users.roblox.com).

use serde_json::{json, Value};
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MonkeTool/0.1";

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .new_agent()
}

#[derive(Debug, Clone)]
pub struct Presence {
    pub online: bool,
    pub location: String,
    pub game: String,
}

/// Query presence for many users at once.
///
/// The API accepts `{"userIds": [..]}`, so one request covers the whole fleet.
/// Retries on 429 with a growing delay, because bursting is what triggers it.
pub fn describe(p: &Presence) -> String {
    match p.location.as_str() {
        "InGame" | "Ingame" => "in game".to_string(),
        "Teleporting" => "teleporting".to_string(),
        "Backgrounded" => "backgrounded".to_string(),
        "Starting" => "starting".to_string(),
        "Launching" => "launching".to_string(),
        "Disconnected" => "disconnected".to_string(),
        "Offline" => "offline".to_string(),
        "Online" => "online (menu)".to_string(),
        other => other.to_lowercase(),
    }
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

pub struct Webhook<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    pub color: u32,
}

pub fn send_webhook(agent: &ureq::Agent, hook: Webhook<'_>) -> Result<(), String> {
    if hook.url.trim().is_empty() {
        return Ok(());
    }
    let payload = json!({
        "username": "Monke Tool",
        "embeds": [{
            "title": hook.title,
            "description": hook.description,
            "color": hook.color,
            "footer": { "text": "Monke Tool · Rust" }
        }]
    });

    agent
        .post(hook.url.trim())
        .header("Content-Type", "application/json")
        .send_json(payload)
        .map_err(|e| format!("webhook failed: {e}"))?;
    Ok(())
}
