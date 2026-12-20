//! Screens and widgets. Visual language: RoALT tokens (monochrome surfaces,
//! hairline rings, white primary action), grouped-by-device information design.

use crate::icons;
use crate::model::{Account, Config, DeviceMode, Level, Status};
use crate::state::{lock, DeviceRow, SharedRef};
use crate::theme as t;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, pos2, vec2,
};

pub use crate::dash::{dashboard, settings_page};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Accounts,
    Devices,
    Settings,
    Logs,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::Dashboard,
        Page::Accounts,
        Page::Devices,
        Page::Settings,
        Page::Logs,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::Dashboard => "Home",
            Page::Accounts => "Accounts",
            Page::Devices => "Devices",
            Page::Settings => "Settings",
            Page::Logs => "Activity",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Page::Dashboard => "Live fleet health, per device and per account",
            Page::Accounts => "Accounts are grouped by the phone they run on",
            Page::Devices => "Where shell commands run",
            Page::Settings => "Intervals, place and notifications",
            Page::Logs => "Everything the engine has done this session",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Page::Dashboard => "dash",
            Page::Accounts => "accts",
            Page::Devices => "devs",
            Page::Settings => "set",
            Page::Logs => "logs",
        }
    }

    fn icon(self) -> icons::Icon {
        match self {
            Page::Dashboard => icons::Icon::Home,
            Page::Accounts => icons::Icon::Accounts,
            Page::Devices => icons::Icon::Device,
            Page::Settings => icons::Icon::Settings,
            Page::Logs => icons::Icon::Activity,
        }
    }
}

pub fn status_color(s: Status) -> Color32 {
    match s {
        Status::Online => t::OK,
        Status::Offline | Status::Timeout => t::ATTENTION,
        Status::Restarting | Status::Launching => t::INFO,
        Status::Failed | Status::Error => t::ERR,
        Status::Idle => t::FG_3,
    }
}

/* ------------------------------ primitives ---------------------------- */

pub fn card(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let resp = Frame::NONE
        .fill(t::SURFACE_1)
        .stroke(t::ring())
        .corner_radius(CornerRadius::same(t::R_LG))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            // Every card fills the width it is given, so cards line up in a
            // column and in a grid without per-call min widths.
            ui.set_min_width(ui.available_width());
            add(ui);
        })
        .response;

    let hover = ui.ctx().animate_bool_with_time(
        egui::Id::new(("card-hover", id)),
        resp.hovered(),
        t::ANIM_FAST,
    );
    if hover > 0.01 {
        let edge = t::lerp(
            Color32::TRANSPARENT,
            Color32::from_rgb(0x3C, 0x3C, 0x3C),
            hover,
        );
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(t::R_LG),
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
    }
    resp
}

/// Fixed-size cell for manual grids: the child reports the full cell rect so
/// column widths and row heights stay exactly where we put them.
fn fixed_cell<R>(
    ui: &mut egui::Ui,
    w: f32,
    h: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(vec2(w, h));
        add(ui)
    })
}

/// Row with a flexing left block and a right-hand action cluster.
///
/// Built as one right-to-left layout with the left block nested inside the
/// leftover space, so the cluster can never be pushed off the edge or paint on
/// top of the text — no reserved pixel widths involved.
fn flex_row(
    ui: &mut egui::Ui,
    right: impl FnOnce(&mut egui::Ui),
    left: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.set_max_width(ui.available_width());
                left(ui);
            });
        });
    });
}

/// Content width left over for a labelled input row (label column included).
fn field_width(ui: &egui::Ui) -> f32 {
    (ui.available_width() - 160.0).clamp(140.0, 420.0)
}

pub fn page_enter(ctx: &egui::Context, page: Page) -> f32 {
    let id = egui::Id::new(("page-start", page.key()));
    let now = ctx.input(|i| i.time);
    let start = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    t::ease_out(((now - start) as f32) / t::ANIM)
}

pub fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    let id = ui.next_auto_id().with("pill-anim");
    let anim = ui.ctx().animate_value_with_time(id, anchor_of(color), 0.22);
    let col = color_at_anchor(anim);
    Frame::NONE
        .fill(t::tint(col))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(t::MICRO).color(col));
        });
}

/// Monogram tile used by every account row (dashboard and accounts page).
pub fn avatar(ui: &mut egui::Ui, name: &str, size: f32) {
    let d = size.max(26.0);
    let (rect, _) = ui.allocate_exact_size(vec2(d, d), Sense::hover());
    let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    ui.painter().circle_filled(rect.center(), d / 2.0, t::SURFACE_3);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        initial,
        FontId::proportional(d * 0.45),
        t::FG,
    );
}

fn anchor_of(color: Color32) -> f32 {
    if color == t::OK {
        1.0
    } else if color == t::ATTENTION {
        2.0
    } else if color == t::INFO {
        3.0
    } else if color == t::ERR {
        4.0
    } else if color == t::WARN {
        5.0
    } else {
        0.0
    }
}

fn color_at_anchor(a: f32) -> Color32 {
    const STOPS: [Color32; 6] = [t::FG_3, t::OK, t::ATTENTION, t::INFO, t::ERR, t::WARN];
    let a = a.clamp(0.0, 5.0);
    let i = a.floor() as usize;
    t::lerp(STOPS[i], STOPS[(i + 1).min(5)], a - i as f32)
}

fn live_dot(ui: &mut egui::Ui, running: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    let c = rect.center();
    if running {
        let now = ui.ctx().input(|i| i.time) as f32;
        let pulse = 0.5 + 0.5 * (now * 2.4).sin();
        let halo = Color32::from_rgba_unmultiplied(
            t::OK.r(),
            t::OK.g(),
            t::OK.b(),
            (70.0 * (1.0 - pulse)) as u8,
        );
        ui.painter().circle_filled(c, 3.4 + 2.6 * pulse, halo);
    }
    ui.painter()
        .circle_filled(c, 3.4, if running { t::OK } else { t::FG_3 });
}

/// Button with a drawn icon. Width comes from the measured label plus a fixed
/// padding, so every button in the app is spaced the same way.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: icons::Icon,
    label: &str,
    fill: Color32,
    fg: Color32,
) -> egui::Response {
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(t::BODY), fg)
        .size()
        .x;
    let width = (14.0 + t::S2 + text_w + 2.0 * t::S3).max(76.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, t::H_MD), Sense::click());
    let enabled = ui.is_enabled();
    let fill = if enabled { fill } else { t::SURFACE_1 };
    let fg = if enabled { fg } else { t::FG_DISABLED };
    let ctx = ui.ctx();
    let hov = ctx.animate_bool_with_time(resp.id.with("hov"), resp.hovered(), t::ANIM_FAST);
    let press = ctx.animate_bool_with_time(
        resp.id.with("press"),
        resp.is_pointer_button_down_on(),
        0.07,
    );

    let lit = Color32::from_rgb(
        fill.r().saturating_add(12),
        fill.g().saturating_add(12),
        fill.b().saturating_add(12),
    );
    let dim = Color32::from_rgb(
        ((fill.r() as f32) * 0.86) as u8,
        ((fill.g() as f32) * 0.86) as u8,
        ((fill.b() as f32) * 0.86) as u8,
    );
    let bg = t::lerp(t::lerp(fill, lit, hov), dim, press);
    let rect = rect.translate(vec2(0.0, press * 0.6));

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(t::R_SM), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(t::R_SM),
        t::ring(),
        StrokeKind::Inside,
    );
    let side = 16.0;
    let icon_rect = Rect::from_center_size(
        pos2(rect.left() + 18.0, rect.center().y),
        vec2(side, side),
    );
    // Lucide stroke ratio (2 on a 24 grid) keeps every glyph equally weighted.
    icons::draw(painter, icon_rect, icon, fg, side * 2.0 / 24.0);
    painter.text(
        pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(t::BODY),
        fg,
    );
    resp
}

fn win_button(ui: &mut egui::Ui, icon: icons::Icon, danger: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 26.0), Sense::click());
    if resp.hovered() {
        let bg = if danger {
            Color32::from_rgb(0xE8, 0x11, 0x23)
        } else {
            t::SURFACE_3
        };
        ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    }
    let fg = if resp.hovered() && danger {
        Color32::WHITE
    } else {
        t::FG_2
    };
    let side = 13.0;
    let icon_rect = Rect::from_center_size(rect.center(), vec2(side, side));
    icons::draw(ui.painter(), icon_rect, icon, fg, side * 2.0 / 24.0);
    resp
}

/// One title pattern for every page: 22 px title + 12 px subtitle + 16 px gap.
pub fn page_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(t::TITLE).strong().color(t::FG));
    ui.label(RichText::new(subtitle).size(t::META).color(t::FG_3));
    ui.add_space(t::S4);
}

/// Small caps label with a hairline rule, used between sections.
pub fn section(ui: &mut egui::Ui, title: &str, note: &str) {
    ui.add_space(t::S1);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(t::SUBTITLE).strong().color(t::FG));
        ui.label(RichText::new(note).size(t::META).color(t::FG_3));
    });
    ui.add_space(t::S1);
}

/* ------------------------------- chrome ------------------------------- */

#[derive(Default)]
pub struct TitlebarAction {
    pub minimize: bool,
    pub maximize: bool,
    pub close: bool,
}

pub fn titlebar(
    ui: &mut egui::Ui,
    page: &mut Page,
    running: bool,
    online: usize,
    total: usize,
    maximized: bool,
) -> TitlebarAction {
    let mut act = TitlebarAction::default();
    let bar = ui.max_rect();

    let drag = ui.interact(bar, ui.id().with("titlebar_drag"), Sense::click_and_drag());
    #[cfg(not(target_os = "android"))]
    {
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
    }
    #[cfg(target_os = "android")]
    let _ = drag;
    let _ = maximized;

    ui.horizontal_centered(|ui| {
        ui.add_space(t::S1);
        ui.label(RichText::new("MONKE").size(t::SUBTITLE).strong().color(t::FG));

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Window controls are meaningless on Android — the OS owns them.
            #[cfg(not(target_os = "android"))]
            {
                act.close = win_button(ui, icons::Icon::Close, true).clicked();
                act.maximize = win_button(
                    ui,
                    if maximized {
                        icons::Icon::Restore
                    } else {
                        icons::Icon::Maximize
                    },
                    false,
                )
                .clicked();
                act.minimize = win_button(ui, icons::Icon::Minimize, false).clicked();
                ui.add_space(t::S2);
            }

            ui.add_space(t::S1);

            Frame::NONE
                .fill(t::ISLAND)
                .stroke(t::ring())
                .corner_radius(CornerRadius::same(255))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    ui.horizontal(|ui| {
                        live_dot(ui, running);
                        ui.label(
                            RichText::new(if running { "monitoring" } else { "stopped" })
                                .size(t::META)
                                .color(t::FG_2),
                        );
                        ui.label(RichText::new("·").size(t::META).color(t::FG_3));
                        ui.label(
                            RichText::new(format!("{online}/{total}"))
                                .size(t::META)
                                .color(if online > 0 { t::FG } else { t::FG_3 }),
                                );
                    });
                });
        });
    });
    nav(ui, bar, page);
    act
}

/// Icon tabs in a floating island; the active one is a white pill with its name.
fn nav(ui: &mut egui::Ui, bar: Rect, page: &mut Page) {
    const H: f32 = 32.0;
    let font = FontId::proportional(t::BODY);
    let items: Vec<(Page, f32, f32)> = Page::ALL
        .iter()
        .copied()
        .filter(|p| page_visible(*p))
        .map(|p| {
            let text = ui
                .painter()
                .layout_no_wrap(p.title().to_owned(), font.clone(), t::FG)
                .size()
                .x;
            let open = ui.ctx().animate_bool_with_time(
                egui::Id::new(("nav-sel", p.key())),
                *page == p,
                t::ANIM,
            );
            (p, 36.0 + open * (text + 14.0), open)
        })
        .collect();
    let width: f32 = items.iter().map(|i| i.1 + 2.0).sum::<f32>() + 4.0;
    let island = Rect::from_center_size(bar.center(), vec2(width, H + 6.0));
    // Diagnostic: one line per frame is too noisy, so only when the set changes.
    #[cfg(target_os = "android")]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LAST: AtomicUsize = AtomicUsize::new(usize::MAX);
        if LAST.swap(items.len(), Ordering::Relaxed) != items.len() {
            let names: Vec<String> = items
                .iter()
                .map(|(p, w, _)| format!("{}:{w:.0}", p.title()))
                .collect();
            log::info!(
                "nav {} tabs at x {:.0}..{:.0}: {}",
                items.len(),
                island.left(),
                island.right(),
                names.join(", ")
            );
        }
    }
    ui.painter().rect_filled(island, CornerRadius::same(255), t::ISLAND);
    ui.painter()
        .rect_stroke(island, CornerRadius::same(255), t::ring(), StrokeKind::Inside);

    let mut x = island.left() + 3.0;
    for (p, w, open) in items {
        let rect = Rect::from_min_size(pos2(x, island.top() + 3.0), vec2(w, H));
        x += w + 2.0;
        let resp = ui
            .interact(rect, ui.id().with(("nav", p.key())), Sense::click())
            .on_hover_text(p.title());
        if resp.clicked() {
            *page = p;
        }
        let base = if resp.hovered() { t::SURFACE_3 } else { t::ISLAND };
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, CornerRadius::same(255), t::lerp(base, t::ACCENT, open));
        let fg = t::lerp(t::FG_2, t::ON_ACCENT, open);
        // Lucide's own ratio is stroke 2 on a 24 grid; give the glyph enough
        // room for that to resolve (15 px turned the gear into a blob).
        let side = 18.0;
        let icon = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(side, side));
        icons::draw(&painter, icon, p.icon(), fg, side * 2.0 / 24.0);
        if open > 0.5 {
            painter.text(
                pos2(rect.left() + 32.0, rect.center().y),
                Align2::LEFT_CENTER,
                p.title(),
                font.clone(),
                fg,
            );
        }
    }
}

/* -------------------------------- charts ------------------------------ */

/// Horizontal usage bar with an inline caption.
fn usage_bar(ui: &mut egui::Ui, label: &str, frac: f32, value: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(t::META).color(t::FG_3));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(t::META).color(t::FG_2));
        });
    });
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), t::SURFACE_3);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 1.0 {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(w, rect.height())),
            CornerRadius::same(3),
            color,
        );
    }
    ui.add_space(t::S1);
}

/* ------------------------------ dashboard ----------------------------- */

/// Blocking notice shown while the app has no root: without it nothing the
/// engine does can work, so this has to be impossible to miss.
///
/// Returns `true` when the user asked to probe again.
pub fn root_warning(ui: &mut egui::Ui, shared: &SharedRef) -> bool {
    let (ok, info) = {
        let s = lock(shared);
        (s.root_ok, s.root_info.clone())
    };
    if ok {
        return false;
    }

    let mut recheck = false;
    Frame::NONE
        .fill(t::SURFACE_1)
        .stroke(Stroke::new(1.0, t::WARN))
        .corner_radius(CornerRadius::same(t::R_MD))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                icons::draw(
                    ui.painter(),
                    Rect::from_center_size(rect.center(), vec2(15.0, 15.0)),
                    icons::Icon::Warn,
                    t::WARN,
                    1.6,
                );
                ui.label(
                    RichText::new("Root access required")
                        .size(t::SUBTITLE)
                        .strong()
                        .color(t::FG),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, icons::Icon::Refresh, "Check again", t::SURFACE_2, t::FG)
                        .clicked()
                    {
                        recheck = true;
                    }
                });
            });
            ui.label(
                RichText::new(
                    "Monke Tool controls Roblox through a root shell: it has to read each                      client's saved account, launch the game and force-stop it. Grant root                      to this app (Magisk, KernelSU or your ROM's root manager) and tap                      Check again. Until then monitoring, scanning and rejoining are disabled.",
                )
                .size(t::META)
                .color(t::FG_2),
            );
            ui.add_space(t::S1);
            ui.label(
                RichText::new(format!("status: {info}"))
                    .size(t::MICRO)
                    .color(t::WARN),
            );
        });
    recheck
}

/// The Devices page only makes sense where several phones can be driven. On
/// Android the app *is* on the one device it controls, so the page is hidden.
pub fn page_visible(page: Page) -> bool {
    #[cfg(target_os = "android")]
    {
        page != Page::Devices
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = page;
        true
    }
}

fn groups_of(cfg: &Config) -> Vec<(String, Vec<usize>)> {
    // Android controls exactly one device — this phone — so every account
    // belongs to the same group no matter what pad_code it was saved with.
    #[cfg(target_os = "android")]
    {
        if cfg.accounts.is_empty() {
            return Vec::new();
        }
        let local = if cfg.pad_code.trim().is_empty() {
            "local".to_string()
        } else {
            cfg.pad_code.clone()
        };
        return vec![(local, (0..cfg.accounts.len()).collect())];
    }

    #[cfg(not(target_os = "android"))]
    {
        let mut out: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, a) in cfg.accounts.iter().enumerate() {
            let pad = if a.pad_code.trim().is_empty() {
                cfg.pad_code.clone()
            } else {
                a.pad_code.clone()
            };
            match out.iter_mut().find(|(p, _)| *p == pad) {
                Some((_, v)) => v.push(i),
                None => out.push((pad, vec![i])),
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

pub fn device_name(devices: &[DeviceRow], pad: &str) -> String {
    devices
        .iter()
        .find(|d| d.pad_code == pad)
        .map(|d| d.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if pad.is_empty() {
                "default device".to_string()
            } else {
                pad.to_string()
            }
        })
}

fn legend(ui: &mut egui::Ui, items: &[(&str, Color32, String)]) {
    ui.horizontal_wrapped(|ui| {
        for (label, color, value) in items {
            let (rect, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(2), *color);
            ui.label(RichText::new(*label).size(t::MICRO).color(t::FG_3));
            ui.label(RichText::new(value).size(t::MICRO).color(t::FG_2));
            ui.add_space(t::S2);
        }
    });
}

pub fn device_card(ui: &mut egui::Ui, tel: &crate::state::Telemetry) {
    card(ui, ("tel", tel.pad_code.clone()), |ui| {
        flex_row(
            ui,
            |ui| {
                if let Some(at) = tel.checked_at {
                    ui.label(
                        RichText::new(format!("{}s ago", at.elapsed().as_secs()))
                            .size(t::MICRO)
                            .color(t::FG_DISABLED),
                    );
                }
                ui.label(
                    RichText::new(&tel.pad_code)
                        .monospace()
                        .size(t::MICRO)
                        .color(t::FG_DISABLED),
                );
            },
            |ui| {
                ui.label(RichText::new(&tel.name).size(t::BODY).strong().color(t::FG));
                pill(
                    ui,
                    &format!("{} clients", tel.clients),
                    if tel.clients > 0 { t::OK } else { t::FG_3 },
                );
                if tel.cpu_pct > 80.0 {
                    pill(ui, &format!("CPU {:.0}%", tel.cpu_pct), t::ERR);
                }
                if tel.temp_c > 45.0 {
                    pill(ui, &format!("{:.0}°C", tel.temp_c), t::WARN);
                }
            },
        );

        if !tel.error.is_empty() {
            ui.label(RichText::new(&tel.error).size(t::MICRO).color(t::ERR));
            return;
        }

        ui.add_space(t::S2);
        legend(
            ui,
            &[
                ("CPU", t::OK, format!("{:.0}%", tel.cpu_pct)),
                ("MEM", t::INFO, format!("{:.0}%", tel.mem_pct() * 100.0)),
                (
                    "LOAD",
                    t::FG_3,
                    format!("{:.1}/{:.1}/{:.1}", tel.load1, tel.load5, tel.load15),
                ),
                ("TEMP", t::WARN, format!("{:.0}°C", tel.temp_c)),
            ],
        );

        // Usage bars sit in one row per two when there is room, so the card
        // stays short on a wide window and stacks on a narrow one.
        let mem = (
            "Memory",
            tel.mem_pct(),
            format!("{} / {} MB", tel.mem_used_mb, tel.mem_total_mb),
            if tel.mem_pct() > 0.9 {
                t::ERR
            } else if tel.mem_pct() > 0.75 {
                t::WARN
            } else {
                t::OK
            },
        );
        let disk = (
            "Storage",
            tel.disk_pct(),
            format!("{:.0} / {:.0} GB", tel.disk_used_gb, tel.disk_total_gb),
            t::INFO,
        );
        let swap = (tel.swap_total_mb > 0).then(|| {
            (
                "Swap",
                tel.swap_pct(),
                format!("{} / {} MB", tel.swap_used_mb, tel.swap_total_mb),
                t::ATTENTION,
            )
        });

        ui.add_space(t::S2);
        let bars: Vec<(&str, f32, String, Color32)> =
            [Some(mem), swap, Some(disk)].into_iter().flatten().collect();
        let wide = ui.available_width() >= 460.0;
        let per_row = if wide { 2 } else { 1 };
        for chunk in bars.chunks(per_row) {
            ui.columns(chunk.len(), |cols| {
                for (i, (label, frac, value, color)) in chunk.iter().enumerate() {
                    usage_bar(&mut cols[i], label, *frac, value, *color);
                }
            });
            ui.add_space(t::S1);
        }

        flex_row(
            ui,
            |ui| {
                ui.label(
                    RichText::new(format!(
                        "total ↓{:.1} GB  ↑{:.1} GB",
                        tel.rx_total as f32 / 1024.0 / 1024.0 / 1024.0,
                        tel.tx_total as f32 / 1024.0 / 1024.0 / 1024.0
                    ))
                    .size(t::MICRO)
                    .color(t::FG_DISABLED),
                );
            },
            |ui| {
                ui.label(RichText::new("NET").size(t::MICRO).color(t::FG_3));
                ui.label(
                    RichText::new(format!("↓ {:.1} KB/s", tel.rx_kbps))
                        .size(t::MICRO)
                        .color(t::OK),
                );
                ui.label(
                    RichText::new(format!("↑ {:.1} KB/s", tel.tx_kbps))
                        .size(t::MICRO)
                        .color(t::INFO),
                );
            },
        );
    });
}

/* ------------------------------- accounts ----------------------------- */

pub struct AccountsOut {
    pub dirty: bool,
    pub detect: bool,
    pub apply: bool,
}

pub fn accounts_page(ui: &mut egui::Ui, cfg: &mut Config, shared: &SharedRef) -> AccountsOut {
    let mut dirty = false;
    let mut detect = false;
    let mut apply = false;

    page_title(
        ui,
        "Accounts",
        if cfg!(target_os = "android") {
            "The clients on this phone"
        } else {
            "Grouped by the phone each account runs on"
        },
    );

    let (detected, detecting, devices) = {
        let s = lock(shared);
        (s.detected.clone(), s.detecting, s.devices.clone())
    };

    section(ui, "Auto setup", "reads each client's signed-in account");
    card(ui, "autosetup", |ui| {
        flex_row(
            ui,
            |ui| {
                let can_scan = cfg.device_mode.can_scan() && !detecting;
                let label = if !cfg.device_mode.can_scan() {
                    "Unavailable"
                } else if detecting {
                    "Scanning…"
                } else {
                    "Scan"
                };
                if ui
                    .add_enabled_ui(can_scan, |ui| {
                        icon_button(ui, icons::Icon::Scan, label, t::ACCENT, t::ON_ACCENT)
                    })
                    .inner
                    .clicked()
                {
                    detect = true;
                }
            },
            |ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(if cfg!(target_os = "android") {
                            "Scan this phone"
                        } else {
                            "Scan every phone"
                        })
                        .size(t::BODY)
                        .strong()
                        .color(t::FG),
                    );
                    ui.label(
                        RichText::new(
                            "Finds the Roblox account signed into each client, like the Termux tool.",
                        )
                        .size(t::META)
                        .color(t::FG_3),
                    );
                });
            },
        );

        if !detected.is_empty() {
            ui.add_space(t::S3);
            for d in &detected {
                ui.horizontal(|ui| {
                    pill(
                        ui,
                        if d.signed_in() { "signed in" } else { "no account" },
                        if d.signed_in() { t::OK } else { t::FG_3 },
                    );
                    ui.label(
                        RichText::new(&d.username)
                            .size(t::META)
                            .color(if d.username.is_empty() { t::FG_3 } else { t::FG }),
                    );
                    ui.label(
                        RichText::new(&d.package)
                            .monospace()
                            .size(t::MICRO)
                            .color(t::FG_3),
                    );
                    ui.label(
                        RichText::new(device_name(&devices, &d.pad_code))
                            .size(t::MICRO)
                            .color(t::FG_3),
                            );
                });
            }
            ui.add_space(t::S2);
            let n = detected.iter().filter(|d| d.signed_in()).count();
            if ui
                .add_enabled_ui(n > 0, |ui| {
                    icon_button(
                        ui,
                        icons::Icon::Plus,
                        &format!("Import {n}"),
                        t::SURFACE_2,
                        t::FG,
                    )
                })
                .inner
                .clicked()
            {
                apply = true;
            }
        }
    });

    // Groups: one block per device.
    let groups = groups_of(cfg);
    let mut remove: Option<usize> = None;
    let mut add_to: Option<String> = None;

    for (pad, indices) in &groups {
        let name = device_name(&devices, pad);
        section(
            ui,
            &name,
            &format!("{} account(s) · {}", indices.len(), if pad.is_empty() { "—" } else { pad }),
        );

        let per_row = if ui.available_width() >= 760.0 { 2 } else { 1 };
        for row in indices.chunks(per_row) {
          ui.columns(per_row, |cols| {
            for (ui, &idx) in cols.iter_mut().zip(row) {
            let Some(acc) = cfg.accounts.get_mut(idx) else {
                continue;
            };
            card(ui, ("acct", idx), |ui| {
                let field_w = (ui.available_width() - 112.0).max(120.0);
                flex_row(
                    ui,
                    |ui| {
                        let del =
                            egui::Button::new(RichText::new("Remove").size(t::META).color(t::ERR))
                                .fill(t::SURFACE_2)
                                .stroke(t::ring())
                                .corner_radius(CornerRadius::same(t::R_SM));
                        if ui.add(del).clicked() {
                            remove = Some(idx);
                        }
                    },
                    |ui| {
                        avatar(ui, &acc.username, t::BODY);
                        ui.label(
                            RichText::new(if acc.username.is_empty() {
                                "new account"
                            } else {
                                &acc.username
                            })
                            .size(t::BODY)
                            .strong()
                            .color(t::FG),
                        );
                    },
                );
                ui.add_space(t::S2);
                egui::Grid::new(("acc", idx))
                    .num_columns(2)
                    .spacing([t::S4, t::S1])
                    .min_col_width(96.0)
                    .show(ui, |ui| {
                        for (label, hint, value) in [
                            ("Username", "main account", &mut acc.username),
                            ("User ID", "123456789", &mut acc.user_id),
                            ("Package", "free.nokaA", &mut acc.package),
                            ("Place ID", "empty = default", &mut acc.server),
                        ] {
                            ui.label(RichText::new(label).size(t::META).color(t::FG_3));
                            dirty |= ui
                                .add(
                                    egui::TextEdit::singleline(value)
                                        .hint_text(hint)
                                        .desired_width(field_w),
                                )
                                .changed();
                            ui.end_row();
                        }
                    });
            });
            }
          });
            ui.add_space(t::S2);
        }

        if icon_button(
            ui,
            icons::Icon::Plus,
            "Add account here",
            t::SURFACE_2,
            t::FG,
        )
        .clicked()
        {
            add_to = Some(pad.clone());
        }
        ui.add_space(t::S2);
    }

    if let Some(i) = remove {
        cfg.accounts.remove(i);
        dirty = true;
    }
    if let Some(pad) = add_to {
        cfg.accounts.push(Account {
            pad_code: pad,
            ..Default::default()
        });
        dirty = true;
    }

    if groups.is_empty() {
        card(ui, "no-groups", |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("No accounts yet").size(t::SUBTITLE).strong().color(t::FG));
            ui.label(
                RichText::new(if cfg!(target_os = "android") {
                    "Scan this phone above, or add an account by hand."
                } else {
                    "Scan your phones above, or add one to the default device."
                })
                    .size(t::META)
                    .color(t::FG_3),
            );
            ui.add_space(t::S2);
            if icon_button(ui, icons::Icon::Plus, "Add account", t::ACCENT, t::ON_ACCENT)
                .clicked()
            {
                cfg.accounts.push(Account::default());
                dirty = true;
            }
        });
    }

    AccountsOut {
        dirty,
        detect,
        apply,
    }
}

/* -------------------------------- devices ----------------------------- */

pub fn devices_page(ui: &mut egui::Ui, cfg: &mut Config, shared: &SharedRef) -> (bool, bool) {
    let mut dirty = false;
    let mut refresh = false;

    page_title(ui, "Devices", "Where shell commands run");

    section(ui, "Transport", "");
    card(ui, "transport", |ui| {
        let field_w = field_width(ui);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("mode")
                .selected_text(cfg.device_mode.label())
                .show_ui(ui, |ui| {
                    for mode in [
                        DeviceMode::LocalShell,
                        DeviceMode::VsCloud,
                        DeviceMode::LocalAdb,
                    ] {
                        if ui
                            .selectable_value(&mut cfg.device_mode, mode, mode.label())
                            .changed()
                        {
                            dirty = true;
                        }
                    }
                });
            match cfg.device_mode {
                DeviceMode::VsCloud => {
                    ui.label(RichText::new("vs.exe").size(t::META).color(t::FG_3));
                    dirty |= ui
                        .add(
                            egui::TextEdit::singleline(&mut cfg.vs_exe)
                                .hint_text("auto-detected")
                                .desired_width(field_w),
                        )
                        .changed();
                }
                DeviceMode::LocalAdb => {
                    ui.label(RichText::new("serial").size(t::META).color(t::FG_3));
                    dirty |= ui
                        .add(
                            egui::TextEdit::singleline(&mut cfg.adb_serial)
                                .hint_text("first device")
                                .desired_width(field_w),
                        )
                        .changed();
                }
                DeviceMode::LocalShell => {
                    ui.label(
                        RichText::new("runs on this phone via su/vu — grant root when prompted")
                            .size(t::META)
                            .color(t::FG_3),
                    );
                }
            }
        });
    });

    let (devices, msg) = {
        let s = lock(shared);
        (s.devices.clone(), s.device_msg.clone())
    };

    section(ui, "Devices", &msg);
    let mut probe: Option<String> = None;
    let mut copied: Option<String> = None;

    if devices.is_empty() {
        card(ui, "devempty", |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(if msg.is_empty() {
                    "No devices loaded yet — press Refresh."
                } else {
                    &msg
                })
                .size(t::META)
                .color(t::FG_3),
                );
        });
    } else {
        let scoped: Vec<String> = {
            let mut v: Vec<String> = cfg
                .accounts
                .iter()
                .map(|a| a.package_or_default().to_string())
                .collect();
            if v.is_empty() {
                v.push("com.roblox.client".to_string());
            }
            v
        };

        for d in &devices {
            let selected = cfg.pad_code == d.pad_code;
            card(ui, &d.pad_code, |ui| {
                flex_row(
                    ui,
                    |ui| {
                        if icon_button(ui, icons::Icon::Refresh, "Test", t::SURFACE_2, t::FG)
                            .clicked()
                        {
                            probe = Some(d.pad_code.clone());
                        }
                        if icon_button(ui, icons::Icon::Device, "Use", t::SURFACE_2, t::FG_2)
                            .clicked()
                        {
                            cfg.pad_code = d.pad_code.clone();
                            dirty = true;
                        }
                        let copy_btn =
                            egui::Button::new(RichText::new("Copy").size(t::META).color(t::FG_2))
                                .fill(t::SURFACE_1)
                                .stroke(t::ring())
                                .corner_radius(CornerRadius::same(t::R_SM));
                        if ui.add(copy_btn).clicked() {
                            ui.ctx().copy_text(d.pad_code.clone());
                            copied = Some(d.pad_code.clone());
                        }
                    },
                    |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&d.name).size(t::BODY).strong().color(t::FG));
                            pill(
                                ui,
                                &d.status,
                                if d.status.contains("Running") {
                                    t::OK
                                } else {
                                    t::FG_3
                                },
                            );
                            if selected {
                                pill(ui, "active", t::FG_2);
                            }
                        });
                        ui.label(
                            RichText::new(format!("{}  ·  Android {}", d.pad_code, d.android))
                                .monospace()
                                .size(t::MICRO)
                                .color(t::FG_3),
                            );
                    });
                    },
                );
            });
            ui.add_space(t::S2);
        }

        if let Some(code) = copied {
            crate::state::log(shared, Level::Info, format!("copied {code} to clipboard"));
        }

        if let Some(pad) = probe {
            let cfg2 = cfg.clone();
            let shared2 = shared.clone();
            std::thread::spawn(move || {
                let script = crate::device::running_script(&scoped);
                let msg = match crate::device::run_script(&cfg2, &pad, &script) {
                    Ok(out) => {
                        let live = out
                            .lines()
                            .filter(|l| {
                                let p: Vec<&str> = l.trim().split('|').collect();
                                p.len() == 3 && !p[2].is_empty()
                            })
                            .count();
                        format!("{pad}: {live} client(s) running")
                    }
                    Err(e) => format!("{pad}: {e}"),
                };
                crate::state::log(&shared2, Level::Info, msg);
            });
        }
    }

    ui.add_space(t::S1);
    if icon_button(
        ui,
        icons::Icon::Refresh,
        "Refresh devices",
        t::SURFACE_2,
        t::FG,
    )
    .clicked()
    {
        refresh = true;
    }

    (dirty, refresh)
}

/* ------------------------------- settings ----------------------------- */

/* --------------------------------- logs ------------------------------- */

pub fn logs_page(ui: &mut egui::Ui, shared: &SharedRef) {
    page_title(ui, "Activity", "Everything the engine has done this session");

    let logs = {
        let s = lock(shared);
        s.logs.clone()
    };

    if icon_button(ui, icons::Icon::Plus, "Copy all", t::SURFACE_2, t::FG).clicked() {
        let text = logs
            .iter()
            .map(|e| format!("[{}] {} {}", e.at, e.level.tag(), e.msg))
            .collect::<Vec<_>>()
            .join("\n");
        ui.ctx().copy_text(text);
    }
    ui.add_space(t::S2);

    Frame::NONE
        .fill(Color32::from_rgb(0x0D, 0x0D, 0x0D))
        .stroke(t::ring())
        .corner_radius(CornerRadius::same(t::R_LG))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let pane_h = (ui.available_height() - t::S1).max(160.0);
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .max_height(pane_h)
                .show(ui, |ui| {
                    if logs.is_empty() {
                        ui.label(RichText::new("nothing yet").size(t::META).color(t::FG_DISABLED));
                    }
                    for e in &logs {
                        let color = match e.level {
                            Level::Ok => t::OK,
                            Level::Warn => t::WARN,
                            Level::Error => t::ERR,
                            Level::Action => t::INFO,
                            Level::Info => t::FG_3,
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&e.at)
                                    .monospace()
                                    .size(t::MICRO)
                                    .color(t::FG_DISABLED),
                            );
                            ui.label(
                                RichText::new(e.level.tag())
                                    .monospace()
                                    .size(t::MICRO)
                                    .color(color),
                            );
                            ui.label(RichText::new(&e.msg).size(t::BODY).color(t::FG_2));
                        });
                    }
                });
        });
}

