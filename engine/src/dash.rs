//! Dashboard and settings screens.

use crate::icons;
use crate::model::{fmt_duration, Config};
use crate::state::{lock, SharedRef, Telemetry};
use crate::theme as t;
use crate::ui::{avatar, card, device_card, device_name, icon_button, page_title, pill, section, status_color};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke};

const GAP: f32 = 10.0;

fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(t::SUBTITLE).color(t::FG_2));
    ui.add_space(t::S2);
}

fn kpi(ui: &mut egui::Ui, name: &str, value: String, note: &str) {
    card(ui, ("kpi", name), |ui| {
        ui.label(RichText::new(name).size(t::META).color(t::FG_3));
        ui.horizontal(|ui| {
            ui.label(RichText::new(value).size(22.0).strong().color(t::FG));
            ui.label(RichText::new(note).size(t::MICRO).color(t::FG_3));
        });
    });
}

/// Plot area with four labelled gridlines.
fn frame(ui: &mut egui::Ui, height: f32, max: f32) -> (egui::Response, egui::Painter, Rect) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(rect);
    let plot = Rect::from_min_max(rect.min + vec2(52.0, 8.0), rect.max - vec2(8.0, 24.0));
    for i in 0..=4 {
        let y = plot.bottom() - plot.height() * i as f32 / 4.0;
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], Stroke::new(1.0, t::LINE));
        let v = format!("{:.0}", max * i as f32 / 4.0);
        p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, v, FontId::proportional(t::MICRO), t::FG_3);
    }
    (resp, p, plot)
}

fn ago(tel: &Telemetry, i: usize) -> String {
    match tel.history.get(i).and_then(|s| s.at) {
        Some(at) => format!("{} ago", fmt_duration(at.elapsed().as_secs())),
        None => String::new(),
    }
}

/// Area chart with one series per phone and a hover readout.
fn area(ui: &mut egui::Ui, devices: &[Telemetry], cpu: bool) {
    const COLORS: [Color32; 4] = [t::OK, t::INFO, t::ATTENTION, t::ERR];
    let value = |tel: &Telemetry, i: usize| {
        let s = tel.history[i];
        if cpu { s.cpu } else { s.mem * tel.mem_total_mb as f32 / 100.0 }
    };
    let max = if cpu {
        100.0
    } else {
        devices.iter().map(|d| d.mem_total_mb as f32).fold(1.0, f32::max)
    };
    ui.horizontal(|ui| {
        for (d, tel) in devices.iter().enumerate() {
            let now = if cpu {
                format!("{}  {:.0}%", tel.name, tel.cpu_pct)
            } else {
                format!("{}  {} / {} MB", tel.name, tel.mem_used_mb, tel.mem_total_mb)
            };
            ui.label(RichText::new(now).size(t::BODY).color(COLORS[d % 4]));
            ui.add_space(t::S3);
        }
    });
    let (resp, p, plot) = frame(ui, 170.0, max);
    let n = devices.iter().map(|d| d.history.len()).max().unwrap_or(0);
    if n < 2 {
        p.text(plot.center(), Align2::CENTER_CENTER, "Waiting for a second sample (about 30 s)", FontId::proportional(t::META), t::FG_3);
        return;
    }
    // Newest samples share the right edge.
    let x = |slot: usize| plot.left() + plot.width() * slot as f32 / (n - 1) as f32;
    let y = |v: f32| plot.bottom() - plot.height() * (v / max).clamp(0.0, 1.0);
    for (d, tel) in devices.iter().enumerate() {
        let color = COLORS[d % 4];
        let len = tel.history.len();
        let pts: Vec<_> = (0..len).map(|i| pos2(x(n - len + i), y(value(tel, i)))).collect();
        let mut mesh = egui::Mesh::default();
        for w in pts.windows(2) {
            let base = mesh.vertices.len() as u32;
            for v in [w[0], w[1], pos2(w[1].x, plot.bottom()), pos2(w[0].x, plot.bottom())] {
                mesh.colored_vertex(v, color.gamma_multiply(0.14));
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        p.add(egui::Shape::mesh(mesh));
        for w in pts.windows(2) {
            p.line_segment([w[0], w[1]], Stroke::new(2.0, color));
        }
    }
    if let Some(longest) = devices.iter().find(|d| d.history.len() == n) {
        for (slot, align) in [(0, Align2::LEFT_CENTER), (n / 2, Align2::CENTER_CENTER), (n - 1, Align2::RIGHT_CENTER)] {
            p.text(pos2(x(slot), plot.bottom() + 12.0), align, ago(longest, slot), FontId::proportional(t::MICRO), t::FG_3);
        }
        if let Some(pos) = resp.hover_pos() {
            let slot = (((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0) * (n - 1) as f32).round() as usize;
            p.line_segment([pos2(x(slot), plot.top()), pos2(x(slot), plot.bottom())], Stroke::new(1.0, t::FG_3));
            let mut text = ago(longest, slot);
            for tel in devices {
                let len = tel.history.len();
                if slot + len >= n {
                    let v = value(tel, slot + len - n);
                    let unit = if cpu { "%" } else { " MB" };
                    text += &format!("\n{}: {v:.0}{unit}", tel.name);
                }
            }
            resp.on_hover_text_at_pointer(text);
        }
    }
}

pub fn dashboard(
    ui: &mut egui::Ui,
    cfg: &Config,
    shared: &SharedRef,
    running: bool,
    on_toggle: &mut dyn FnMut(),
    on_rejoin: &mut dyn FnMut(usize),
) {
    let (online, total, restarts, devices, tels, accounts, started) = {
        let s = lock(shared);
        let (o, tl, r, _) = crate::state::totals(&s);
        (o, tl, r, s.devices.clone(), s.telemetry.clone(), s.accounts.clone(), s.started)
    };
    ui.spacing_mut().item_spacing = vec2(GAP, 10.0);

    ui.horizontal(|ui| {
        ui.label(RichText::new("Dashboard").size(t::TITLE).strong().color(t::FG));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (label, icon, fill, fg) = if running {
                ("Stop monitoring", icons::Icon::Stop, t::SURFACE_3, t::ERR)
            } else {
                ("Start monitoring", icons::Icon::Play, t::ACCENT, t::ON_ACCENT)
            };
            if icon_button(ui, icon, label, fill, fg).clicked() {
                on_toggle();
            }
        });
    });

    // Summed over phones, from the samples currently held.
    let (mut avg, mut peak) = (0.0, 0.0);
    for d in &tels {
        let mb = d.mem_total_mb as f32 / 100.0;
        let len = d.history.len().max(1) as f32;
        avg += d.history.iter().map(|s| s.mem * mb).sum::<f32>() / len;
        peak += d.history.iter().map(|s| s.mem * mb).fold(0.0, f32::max);
    }
    let uptime = if running { fmt_duration(started.elapsed().as_secs()) } else { "Off".into() };

    ui.columns(4, |c| {
        kpi(&mut c[0], "Accounts online", format!("{online}/{total}"), &format!("{restarts} rejoins"));
        kpi(&mut c[1], "Average RAM", format!("{avg:.0}"), "MB");
        kpi(&mut c[2], "Peak RAM", format!("{peak:.0}"), "MB");
        kpi(&mut c[3], "Uptime", uptime, "");
    });

    section(ui, "Accounts", &format!("{online} of {total} online"));
    let per_row = ((ui.available_width() / 280.0) as usize).clamp(1, 4);
    let ids: Vec<usize> = (0..accounts.len().min(cfg.accounts.len())).collect();
    for row in ids.chunks(per_row) {
        ui.columns(per_row, |cols| {
            for (col, &idx) in cols.iter_mut().zip(row) {
                let (rt, acc) = (&accounts[idx], &cfg.accounts[idx]);
                card(col, ("account", idx), |ui| {
                    ui.horizontal(|ui| {
                        avatar(ui, &acc.username, 30.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&acc.username).size(t::BODY).strong());
                            let device = device_name(&devices, &cfg.effective_pad(acc));
                            ui.label(RichText::new(device).size(t::META).color(t::FG_3));
                        });
                    });
                    ui.horizontal(|ui| {
                        pill(ui, rt.status.label(), status_color(rt.status));
                        ui.label(RichText::new(rt.uptime().unwrap_or_default()).size(t::META).color(t::FG_3));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled_ui(!rt.status.is_busy(), |ui| {
                                if icon_button(ui, icons::Icon::Refresh, "Rejoin", t::SURFACE_2, t::FG).clicked() {
                                    on_rejoin(idx);
                                }
                            });
                        });
                    });
                });
            }
        });
        ui.add_space(GAP);
    }

    ui.columns(2, |cols| {
        card(&mut cols[0], "mem-time", |ui| {
            title(ui, "Memory over time (MB)");
            area(ui, &tels, false);
        });
        card(&mut cols[1], "cpu-time", |ui| {
            title(ui, "CPU over time (%)");
            area(ui, &tels, true);
        });
    });
    section(
        ui,
        if cfg!(target_os = "android") { "This phone" } else { "Phones" },
        "swap, storage, load and network",
    );
    let per_row = if ui.available_width() >= 900.0 { 2 } else { 1 };
    for row in tels.chunks(per_row) {
        ui.columns(per_row, |cols| {
            for (col, d) in cols.iter_mut().zip(row) {
                device_card(col, d);
            }
        });
        ui.add_space(GAP);
    }
}

fn tile(ui: &mut egui::Ui, name: &str, help: &str, add: impl FnOnce(&mut egui::Ui)) {
    card(ui, ("tile", name), |ui| {
        ui.set_min_height(112.0);
        ui.label(RichText::new(name).size(t::SUBTITLE).strong().color(t::FG));
        ui.label(RichText::new(help).size(t::META).color(t::FG_3));
        ui.add_space(t::S4);
        add(ui);
    });
}

fn stepper(ui: &mut egui::Ui, v: &mut u64, min: u64, max: u64, step: u64, unit: &str) -> bool {
    let before = *v;
    ui.horizontal(|ui| {
        let size = vec2(36.0, 34.0);
        if ui.add_sized(size, egui::Button::new("−")).clicked() {
            *v = v.saturating_sub(step).max(min);
        }
        ui.add_sized(vec2(72.0, 34.0), egui::DragValue::new(v).range(min..=max).suffix(unit));
        if ui.add_sized(size, egui::Button::new("+")).clicked() {
            *v = (*v + step).min(max);
        }
    });
    *v != before
}

fn toggle(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(48.0, 26.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let a = ui.ctx().animate_bool(resp.id, *on);
    ui.painter().rect_filled(rect, 13, t::lerp(t::SURFACE_3, t::ACCENT, a));
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, a);
    ui.painter().circle_filled(pos2(x, rect.center().y), 9.0, t::lerp(t::FG_2, t::ON_ACCENT, a));
    resp.clicked()
}

fn text_field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> bool {
    let edit = egui::TextEdit::singleline(value)
        .hint_text(hint)
        .desired_width(f32::INFINITY)
        .margin(vec2(10.0, 8.0));
    ui.add(edit).changed()
}

pub fn settings_page(ui: &mut egui::Ui, cfg: &mut Config) -> bool {
    let mut dirty = false;
    ui.spacing_mut().item_spacing = vec2(GAP, 10.0);
    page_title(ui, "Settings", "Changes save automatically");

    section(ui, "Game", "where accounts rejoin");
    ui.columns(2, |c| {
        tile(&mut c[0], "Default place ID", "Used when an account has none of its own", |ui| {
            dirty |= text_field(ui, &mut cfg.default_server, "e.g. 1234567890");
        });
        tile(&mut c[1], "Clean start", "Close every Roblox client before first launch", |ui| {
            dirty |= toggle(ui, &mut cfg.kill_all_before_launch);
        });
    });
    ui.add_space(GAP);
    let mut kill_after = cfg.kill_all_after_min;
    ui.columns(2, |c| {
        tile(&mut c[0], "Full restart every", "Kill and relaunch all clients (0 = off)", |ui| {
            dirty |= stepper(ui, &mut kill_after, 0, 1440, 10, " min");
        });
    });
    cfg.kill_all_after_min = kill_after;

    section(ui, "Monitoring", "polling, recovery and the executor check");
    let mut fails = cfg.max_failures as u64;
    let mut poll = cfg.poll_secs;
    let mut grace = cfg.teleport_grace_s;
    ui.columns(3, |c| {
        tile(&mut c[0], "Poll every", "Idle check interval (logcat wakes it instantly)", |ui| {
            dirty |= stepper(ui, &mut poll, 1, 60, 1, " s");
        });
        tile(&mut c[1], "Teleport grace", "Max time a teleport may stay in flight", |ui| {
            dirty |= stepper(ui, &mut grace, 5, 300, 5, " s");
        });
        tile(&mut c[2], "Max failures", "Stop retrying after this many", |ui| {
            dirty |= stepper(ui, &mut fails, 1, 50, 1, "");
        });
    });
    ui.add_space(GAP);
    let mut exec_wait = cfg.exec_wait_s;
    let mut wait = cfg.launch_wait_s as u64;
    let mut settle = cfg.launch_in_game_delay_s;
    ui.columns(3, |c| {
        tile(&mut c[0], "Executor wait", "Heartbeat window after each loaded join", |ui| {
            dirty |= stepper(ui, &mut exec_wait, 10, 300, 5, " s");
        });
        tile(&mut c[1], "Wait for pid", "Launch wait per client", |ui| {
            dirty |= stepper(ui, &mut wait, 5, 120, 5, " s");
        });
        tile(&mut c[2], "In-game settle", "Wait after a join before the next launch", |ui| {
            dirty |= stepper(ui, &mut settle, 0, 60, 1, " s");
        });
    });
    ui.add_space(GAP);
    ui.columns(3, |c| {
        tile(&mut c[0], "Executor check", "Restart when the autoexec heartbeat is missing", |ui| {
            dirty |= toggle(ui, &mut cfg.exec_check);
        });
        tile(&mut c[1], "Launch timeout", "How long a client may take to join", |ui| {
            dirty |= stepper(ui, &mut cfg.launch_timeout, 30, 600, 10, " s");
        });
        tile(&mut c[2], "Low memory limit", "Restart under this free-memory percent (0 = off)", |ui| {
            let mut low = cfg.low_mem_pct as u64;
            if stepper(ui, &mut low, 0, 50, 1, " %") {
                cfg.low_mem_pct = low as u32;
                dirty = true;
            }
        });
    });
    ui.add_space(GAP);
    ui.columns(3, |c| {
        tile(&mut c[0], "Focus guard", "Bring a backgrounded client back to the front", |ui| {
            dirty |= toggle(ui, &mut cfg.focus_guard);
        });
        tile(&mut c[1], "Ban detection", "Stop restarting an account after an experience ban", |ui| {
            dirty |= toggle(ui, &mut cfg.check_ban);
        });
    });
    cfg.max_failures = fails as u32;
    cfg.poll_secs = poll;
    cfg.teleport_grace_s = grace;
    cfg.exec_wait_s = exec_wait;
    cfg.launch_wait_s = wait as u32;
    cfg.launch_in_game_delay_s = settle;

    ui.add_space(GAP);
    section(ui, "Webhook", "Discord status message and event alerts");
    tile(ui, "Webhook URL", "Leave empty to turn every webhook off", |ui| {
        dirty |= text_field(ui, &mut cfg.webhook_url, "https://discord.com/api/webhooks/...");
    });
    ui.add_space(GAP);
    let mut interval = cfg.webhook_interval_s;
    tile(ui, "Status interval", "How often the live status message is edited (0 = events only)", |ui| {
        dirty |= stepper(ui, &mut interval, 0, 3600, 30, " s");
    });
    tile(ui, "Ping user ID", "Discord user id mentioned on a ban (empty = no ping)", |ui| {
        dirty |= text_field(ui, &mut cfg.webhook_ping, "e.g. 123456789012345678");
    });
    cfg.webhook_interval_s = interval;
    ui.add_space(GAP);
    ui.columns(3, |c| {
        tile(&mut c[0], "Accounts table", "Colored accounts block in the embed", |ui| {
            dirty |= toggle(ui, &mut cfg.webhook_accounts);
        });
        tile(&mut c[1], "Cookies in account file", "Include cookie lines in accounts.txt", |ui| {
            dirty |= toggle(ui, &mut cfg.webhook_cookies);
        });
        tile(&mut c[2], "Accounts file on change", "Send accounts.txt when an account/cookie changes", |ui| {
            dirty |= toggle(ui, &mut cfg.webhook_accounts_file);
        });
    });
    ui.add_space(GAP);
    ui.columns(3, |c| {
        tile(&mut c[0], "Device block", "CPU, RAM, Swap, Disk, Temp and uptime", |ui| {
            dirty |= toggle(ui, &mut cfg.webhook_device);
        });
        tile(&mut c[1], "Event alerts", "Full status message on rejoin and ban", |ui| {
            dirty |= toggle(ui, &mut cfg.webhook_events);
        });
        tile(&mut c[2], "Screenshot", "Attach screen.png to webhook messages", |ui| {
            dirty |= toggle(ui, &mut cfg.webhook_screenshot);
        });
    });

    ui.add_space(GAP);
    let path = format!("Config file: {}", Config::config_path().display());
    ui.label(RichText::new(path).size(t::MICRO).color(t::FG_3));
    dirty
}
