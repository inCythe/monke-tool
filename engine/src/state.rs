//! Shared state between the UI thread and the monitoring engine.

use crate::model::{fmt_duration, Account, AccountRuntime, Config, Level, LogEntry};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const MAX_LOGS: usize = 500;

/// One sample of fleet health, kept for the dashboard graphs.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub online: usize,
    pub total: usize,
    pub restarts: u32,
}

/// One point of per-device history for the little charts.
#[derive(Clone, Copy, Debug, Default)]
pub struct TelSample {
    pub cpu: f32,
    pub mem: f32,
    pub rx: f32,
    pub tx: f32,
    pub at: Option<Instant>,
}

pub const MAX_TEL_SAMPLES: usize = 120;

/// Live numbers pulled from a phone's shell.
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub pad_code: String,
    pub name: String,
    pub mem_total_mb: u32,
    pub mem_used_mb: u32,
    pub swap_total_mb: u32,
    pub swap_used_mb: u32,
    pub disk_total_gb: f32,
    pub disk_used_gb: f32,
    pub load1: f32,
    pub load5: f32,
    pub load15: f32,
    pub cpu_pct: f32,
    pub rx_total: u64,
    pub tx_total: u64,
    pub rx_kbps: f32,
    pub tx_kbps: f32,
    pub temp_c: f32,
    pub clients: u32,
    pub error: String,
    pub checked_at: Option<Instant>,
    pub history: VecDeque<TelSample>,
}

impl Telemetry {
    pub fn mem_pct(&self) -> f32 {
        if self.mem_total_mb == 0 {
            0.0
        } else {
            self.mem_used_mb as f32 / self.mem_total_mb as f32
        }
    }

    pub fn swap_pct(&self) -> f32 {
        if self.swap_total_mb == 0 {
            0.0
        } else {
            self.swap_used_mb as f32 / self.swap_total_mb as f32
        }
    }

    pub fn disk_pct(&self) -> f32 {
        if self.disk_total_gb <= 0.0 {
            0.0
        } else {
            self.disk_used_gb / self.disk_total_gb
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeviceRow {
    pub pad_code: String,
    pub name: String,
    pub status: String,
    pub model: String,
    pub android: String,
}

pub struct Shared {
    pub running: bool,
    /// Latest saved config. The engine reads this each cycle so edits made in
    /// the UI take effect without restarting monitoring.
    pub config: Config,
    pub accounts: Vec<AccountRuntime>,
    pub logs: Vec<LogEntry>,
    pub devices: Vec<DeviceRow>,
    pub device_msg: String,
    /// Accounts found on the device by the auto-setup scan.
    pub detected: Vec<crate::device::DetectedApp>,
    pub detecting: bool,
    /// Rolling fleet history for the charts.
    pub history: VecDeque<Sample>,
    /// Per-device live telemetry.
    pub telemetry: Vec<Telemetry>,
    pub started: Instant,
    /// Incremented by the engine whenever it changes something worth repainting.
    pub revision: u64,
    /// Result of the root probe: `true` once a shell returned uid=0.
    pub root_ok: bool,
    /// Human-readable root status ("root via su", "no root (su: permission denied)").
    pub root_info: String,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            running: false,
            config: Config::default(),
            accounts: Vec::new(),
            logs: Vec::new(),
            devices: Vec::new(),
            device_msg: String::new(),
            detected: Vec::new(),
            detecting: false,
            history: VecDeque::new(),
            telemetry: Vec::new(),
            started: Instant::now(),
            revision: 0,
            root_ok: false,
            root_info: "checking…".into(),
        }
    }
}

pub type SharedRef = Arc<Mutex<Shared>>;

pub fn lock(shared: &SharedRef) -> std::sync::MutexGuard<'_, Shared> {
    // A poisoned lock only means a previous holder panicked; the data is still
    // structurally sound, so recover instead of propagating the panic.
    match shared.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// The UI context, so worker threads can wake the window when they change
/// something. Without this the dashboard only redraws when the user touches it:
/// egui sleeps between frames and has no idea the engine moved.
static UI_CTX: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub fn attach_ui(ctx: eframe::egui::Context) {
    if UI_CTX.set(ctx.clone()).is_err() {
        return;
    }
    // Android stops handing frames to a window that lost focus, and while no
    // frame runs nothing inside the UI can ask for one — a deadlock in practice:
    // the dashboard sat on stale numbers until the user touched it. Two pokes a
    // second from outside the render loop break that cycle; requests are cheap
    // and ignored while the surface is gone.
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        ctx.request_repaint();
    });
}

/// Ask for one more frame. Cheap and safe to call from any thread.
pub fn wake() {
    if let Some(ctx) = UI_CTX.get() {
        ctx.request_repaint();
    }
}

pub fn log(shared: &SharedRef, level: Level, msg: impl Into<String>) {
    let mut s = lock(shared);
    push_log(&mut s, level, msg);
}

fn push_log(s: &mut Shared, level: Level, msg: impl Into<String>) {
    let at = fmt_duration(s.started.elapsed().as_secs());
    let msg = msg.into();
    // Mirror to Android's log so engine behaviour is inspectable with
    // `logcat -s monke` (the in-app list is unreadable over a screenshot).
    #[cfg(target_os = "android")]
    {
        let line = format!("{at} {:?} {msg}", level);
        match level {
            Level::Error => log::error!("{line}"),
            Level::Warn => log::warn!("{line}"),
            _ => log::info!("{line}"),
        }
    }
    s.logs.push(LogEntry { at, level, msg });
    if s.logs.len() > MAX_LOGS {
        let drop = s.logs.len() - MAX_LOGS;
        s.logs.drain(0..drop);
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    wake();
}

pub fn set_status(
    shared: &SharedRef,
    index: usize,
    status: crate::model::Status,
    detail: impl Into<String>,
) {
    let mut s = lock(shared);
    if let Some(rt) = s.accounts.get_mut(index) {
        if rt.status != status {
            if status.is_online() {
                rt.online_since = Some(Instant::now());
            } else {
                rt.online_since = None;
            }
        }
        rt.status = status;
        rt.detail = detail.into();
        rt.last_check = Some(Instant::now());
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    wake();
}

/// Single label mapping used by the Android UI (JNI) and the runtime state
/// file consumed by the web dashboard, so both always show the same state.
pub fn account_label(status: crate::model::Status, detail: &str) -> &'static str {
    match detail.to_ascii_lowercase().as_str() {
        "in game" => "In game",
        "teleporting" => "Teleporting",
        "backgrounded" => "Backgrounded",
        "starting" => "Launching",
        "launching" | "queued" | "starting client" | "waiting to join" => "Launching",
        "restarting" | "manual rejoin" | "executor not loaded" => "Restarting",
        "disconnected" => "Disconnected",
        "banned (stopped)" => "Banned",
        "frozen" | "low memory" | "not responding" | "app closed"
        | "app restarted itself" | "stuck loading" => "Offline",
        "offline" | "teleport timed out" => "Offline",
        _ => status.label(),
    }
}

/// Write the engine's resolved account states to disk (atomic rename) for the
/// web dashboard. Freshness is the epoch in the first field of each line.
pub fn write_runtime_state(shared: &SharedRef) {
    let s = lock(shared);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut out = String::new();
    for rt in &s.accounts {
        let detail = rt.detail.to_ascii_lowercase();
        let label = account_label(rt.status, &rt.detail);
        let online_like = matches!(
            detail.as_str(),
            "in game" | "teleporting" | "backgrounded" | "starting"
        );
        let exec = if s.config.exec_check && online_like {
            match rt.exec {
                Some(true) => "loaded",
                Some(false) => "missing",
                None => "",
            }
        } else {
            ""
        };
        out.push_str(&format!(
            "RT|{}|{}|{}|{}|{}|{}\n",
            now,
            rt.account.username,
            label,
            exec,
            rt.timer,
            rt.account.package_or_default()
        ));
    }
    let path = crate::model::Config::runtime_state_path();
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, out).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub fn clear_runtime_state() {
    let _ = std::fs::remove_file(crate::model::Config::runtime_state_path());
}

/// Keep the fleet history bounded (about 30 minutes at 5 s cadence).
pub const MAX_SAMPLES: usize = 360;

pub fn record_sample(s: &mut Shared) {
    let online = s
        .accounts
        .iter()
        .filter(|a| {
            a.detail.eq_ignore_ascii_case("in game")
                || a.detail.eq_ignore_ascii_case("teleporting")
        })
        .count();
    let total = s.accounts.len();
    let restarts: u32 = s.accounts.iter().map(|a| a.restarts).sum();
    if total == 0 {
        return;
    }
    s.history
        .push_back(Sample { online, total, restarts });
    while s.history.len() > MAX_SAMPLES {
        s.history.pop_front();
    }
}

pub fn totals(s: &Shared) -> (usize, usize, u32, usize) {
    let online = s.accounts.iter().filter(|a| a.status.is_online()).count();
    let total = s.accounts.len();
    let restarts: u32 = s.accounts.iter().map(|a| a.restarts).sum();
    let watching = s.accounts.iter().filter(|a| a.status != crate::model::Status::Idle).count();
    (online, total, restarts, watching)
}

fn account_key(account: &Account) -> String {
    let id = account.user_id.trim();
    if !id.is_empty() {
        return format!("id:{id}");
    }
    let name = account.username.trim();
    if !name.is_empty() {
        return format!("name:{}", name.to_lowercase());
    }
    format!(
        "new:{}:{}:{}",
        account.package.trim(),
        account.pad_code.trim(),
        account.server.trim()
    )
}

/// Rebuild the runtime list from edited config while preserving status,
/// counters and uptime for accounts that still represent the same user.
pub fn sync_accounts(s: &mut Shared, accounts: &[Account]) {
    let old = std::mem::take(&mut s.accounts);
    let mut used = vec![false; old.len()];
    let mut next = Vec::with_capacity(accounts.len());

    for account in accounts {
        let key = account_key(account);
        let found = old
            .iter()
            .enumerate()
            .find(|(i, rt)| !used[*i] && account_key(&rt.account) == key)
            .map(|(i, _)| i);
        if let Some(i) = found {
            used[i] = true;
            let mut rt = old[i].clone();
            rt.account = account.clone();
            next.push(rt);
        } else {
            next.push(AccountRuntime::new(account.clone()));
        }
    }

    s.accounts = next;
    s.revision = s.revision.wrapping_add(1);
}
