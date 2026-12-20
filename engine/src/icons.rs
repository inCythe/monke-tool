//! Vector icons, drawn from the actual Lucide path data.
//!
//! The UI used to hand-draw rough approximations on a 16×16 grid, which looked
//! uneven and made several icons read alike. This module embeds the real Lucide
//! `d` strings (24×24 grid, stroke 2) and renders them through a tiny SVG-path
//! parser, so every glyph is exactly what Lucide ships and they stay distinct.
//!
//! No font and no image assets are involved: shapes are painted, so they scale
//! cleanly and always take the theme colour.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Home,
    Accounts,
    Device,
    Settings,
    Activity,
    /// Brand mark — Lucide `refresh-cw` (matches the launcher icon).
    Monkey,
    Scan,
    Refresh,
    Plus,
    Play,
    Stop,
    Minimize,
    Maximize,
    Restore,
    Close,
    /// Lucide `triangle-alert` — used by the root warning.
    Warn,
}

impl Icon {
    pub fn from_page(page: &str) -> Self {
        match page {
            "Home" => Icon::Home,
            "Accounts" => Icon::Accounts,
            "Devices" => Icon::Device,
            "Settings" => Icon::Settings,
            _ => Icon::Activity,
        }
    }

    /// Lucide path data (`d`) and primitives, on the 24×24 grid.
    fn glyph(self) -> Glyph {
        match self {
            Icon::Home => Glyph {
                paths: &[
                    "M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8",
                    "M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
                ],
                circles: &[],
                rects: &[],
            },
            Icon::Accounts => Glyph {
                paths: &[
                    "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2",
                    "M16 3.128a4 4 0 0 1 0 7.744",
                    "M22 21v-2a4 4 0 0 0-3-3.87",
                ],
                circles: &[(9.0, 7.0, 4.0)],
                rects: &[],
            },
            Icon::Device => Glyph {
                paths: &["M12 18h.01"],
                circles: &[],
                rects: &[(6.0, 2.0, 12.0, 20.0, 2.0)],
            },
            // Lucide `sliders-horizontal`. The gear (`settings`) is one very
            // dense path that turns to mush — and often disappears — at the
            // 18 px the nav bar uses, so the sliders glyph is used instead.
            Icon::Settings => Glyph {
                paths: &[
                    "M10 5H3",
                    "M12 19H3",
                    "M14 3v4",
                    "M16 17v4",
                    "M21 12h-9",
                    "M21 19h-5",
                    "M21 5h-7",
                    "M8 10v4",
                    "M8 12H3",
                ],
                circles: &[],
                rects: &[],
            },
            Icon::Activity => Glyph {
                paths: &[
                    "M3 5h.01",
                    "M3 12h.01",
                    "M3 19h.01",
                    "M8 5h13",
                    "M8 12h13",
                    "M8 19h13",
                ],
                circles: &[],
                rects: &[],
            },
            Icon::Monkey | Icon::Refresh => Glyph {
                paths: &[
                    "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8",
                    "M21 3v5h-5",
                    "M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16",
                    "M8 16H3v5",
                ],
                circles: &[],
                rects: &[],
            },
            Icon::Scan => Glyph {
                paths: &[
                    "M3 7V5a2 2 0 0 1 2-2h2",
                    "M17 3h2a2 2 0 0 1 2 2v2",
                    "M21 17v2a2 2 0 0 1-2 2h-2",
                    "M7 21H5a2 2 0 0 1-2-2v-2",
                    "M7 12h10",
                ],
                circles: &[],
                rects: &[],
            },
            Icon::Plus => Glyph {
                paths: &["M5 12h14", "M12 5v14"],
                circles: &[],
                rects: &[],
            },
            Icon::Play => Glyph {
                paths: &["M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"],
                circles: &[],
                rects: &[],
            },
            Icon::Stop | Icon::Maximize => Glyph {
                paths: &[],
                circles: &[],
                rects: &[(3.0, 3.0, 18.0, 18.0, 2.0)],
            },
            Icon::Minimize => Glyph {
                paths: &["M5 12h14"],
                circles: &[],
                rects: &[],
            },
            Icon::Restore => Glyph {
                paths: &["M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"],
                circles: &[],
                rects: &[(8.0, 8.0, 14.0, 14.0, 2.0)],
            },
            Icon::Close => Glyph {
                paths: &["M18 6 6 18", "m6 6 12 12"],
                circles: &[],
                rects: &[],
            },
            Icon::Warn => Glyph {
                paths: &[
                    "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3",
                    "M12 9v4",
                    "M12 17h.01",
                ],
                circles: &[],
                rects: &[],
            },
        }
    }
}

struct Glyph {
    paths: &'static [&'static str],
    /// `(cx, cy, r)`
    circles: &'static [(f32, f32, f32)],
    /// `(x, y, w, h, rx)`
    rects: &'static [(f32, f32, f32, f32, f32)],
}

/// Draw `icon` inside `rect`, stroked `width` pixels wide.
pub fn draw(painter: &Painter, rect: Rect, icon: Icon, color: Color32, width: f32) {
    let stroke = Stroke::new(width.max(0.6), color);
    let side = rect.width().min(rect.height());
    let scale = side / 24.0;
    let origin = Pos2::new(
        rect.center().x - side / 2.0,
        rect.center().y - side / 2.0,
    );
    let map = |p: (f32, f32)| Pos2::new(origin.x + p.0 * scale, origin.y + p.1 * scale);
    let cap = (width.max(0.6) / 2.0).max(0.3);

    for poly in shapes(icon) {
        let pts: Vec<Pos2> = poly.iter().copied().map(map).collect();
        match pts.len() {
            0 => {}
            1 => {
                painter.circle_filled(pts[0], cap, color);
            }
            _ => {
                // Lucide writes a dot as a two-point stub ("M12 18h.01"). Only
                // that counts — a finely sampled circle also has tiny segments
                // and must still be stroked, not collapsed to a dot.
                let is_stub = poly.len() <= 2;
                let total: f32 = pts
                    .windows(2)
                    .map(|w| w[0].distance(w[1]))
                    .sum();
                if is_stub && total < 1.0 {
                    painter.circle_filled(pts[0], cap, color);
                    continue;
                }
                painter.add(Shape::line(pts.clone(), stroke));
                // Round caps, which egui's polyline does not draw itself.
                painter.circle_filled(pts[0], cap, color);
                painter.circle_filled(pts[pts.len() - 1], cap, color);
            }
        }
    }
}

/// Parsed polylines per icon (24×24 space), built once and leaked so every
/// caller gets a plain `&'static` slice — no re-parsing on each frame.
fn shapes(icon: Icon) -> &'static [Vec<(f32, f32)>] {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<Icon, &'static [Vec<(f32, f32)>]>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = guard.get(&icon) {
        return v;
    }

    let glyph = icon.glyph();
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    for d in glyph.paths {
        out.extend(parse_path(d));
    }
    for &(cx, cy, r) in glyph.circles {
        out.push(sample_circle(cx, cy, r));
    }
    for &(x, y, w, h, rx) in glyph.rects {
        out.push(sample_round_rect(x, y, w, h, rx));
    }
    // Leaked on purpose: a handful of tiny vectors for the process lifetime.
    let leaked: &'static [Vec<(f32, f32)>] = Box::leak(out.into_boxed_slice());
    guard.insert(icon, leaked);
    leaked
}

fn sample_circle(cx: f32, cy: f32, r: f32) -> Vec<(f32, f32)> {
    (0..=64)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 64.0;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn sample_round_rect(x: f32, y: f32, w: f32, h: f32, rx: f32) -> Vec<(f32, f32)> {
    let rx = rx.min(w / 2.0).min(h / 2.0);
    let mut pts = Vec::new();
    let corners = [
        (x + w - rx, y + rx, -std::f32::consts::FRAC_PI_2), // top-right
        (x + w - rx, y + h - rx, 0.0),                      // bottom-right
        (x + rx, y + h - rx, std::f32::consts::FRAC_PI_2),  // bottom-left
        (x + rx, y + rx, std::f32::consts::PI),             // top-left
    ];
    for (cx, cy, start) in corners {
        for k in 0..=8 {
            let a = start + k as f32 * std::f32::consts::FRAC_PI_2 / 8.0;
            pts.push((cx + rx * a.cos(), cy + rx * a.sin()));
        }
    }
    pts.push(pts[0]);
    pts
}

/* ----------------------------- SVG path parser ---------------------------- */

fn tokenize(d: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut num = String::new();
    let mut push = |n: &mut String, out: &mut Vec<String>| {
        if !n.is_empty() {
            out.push(std::mem::take(n));
        }
    };
    for ch in d.chars() {
        match ch {
            'M' | 'm' | 'L' | 'l' | 'H' | 'h' | 'V' | 'v' | 'A' | 'a' | 'C' | 'c' | 'Q' | 'q'
            | 'Z' | 'z' => {
                push(&mut num, &mut out);
                out.push(ch.to_string());
            }
            '0'..='9' | '.' => num.push(ch),
            '-' | '+' => {
                // A sign starts a new number unless it follows an exponent.
                if !num.is_empty() && !num.ends_with(['e', 'E']) {
                    push(&mut num, &mut out);
                }
                num.push(ch);
            }
            'e' | 'E' => num.push(ch),
            _ => push(&mut num, &mut out),
        }
    }
    push(&mut num, &mut out);
    out
}

/// SVG arc (endpoint parameterisation) → sampled points.
#[allow(clippy::too_many_arguments)]
fn arc_points(
    x0: f32, y0: f32, rx: f32, ry: f32, rot: f32, large: bool, sweep: bool, x1: f32, y1: f32,
) -> Vec<(f32, f32)> {
    if rx == 0.0 || ry == 0.0 {
        return vec![(x1, y1)];
    }
    let phi = rot.to_radians();
    let (sin_p, cos_p) = phi.sin_cos();
    let dx2 = (x0 - x1) / 2.0;
    let dy2 = (y0 - y1) / 2.0;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lam > 1.0 {
        let s = lam.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den > 0.0 { (num / den).max(0.0).sqrt() } else { 0.0 };
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos_p * cxp - sin_p * cyp + (x0 + x1) / 2.0;
    let cy = sin_p * cxp + cos_p * cyp + (y0 + y1) / 2.0;

    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let n = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let a = if n > 0.0 { (dot / n).clamp(-1.0, 1.0).acos() } else { 0.0 };
        if ux * vy - uy * vx < 0.0 { -a } else { a }
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut dtheta = angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f32::consts::TAU;
    }
    let steps = ((dtheta.abs() / (std::f32::consts::PI / 24.0)) as usize).max(8);
    (1..=steps)
        .map(|i| {
            let th = theta1 + dtheta * i as f32 / steps as f32;
            let (s, c) = th.sin_cos();
            (
                cx + rx * c * cos_p - ry * s * sin_p,
                cy + rx * c * sin_p + ry * s * cos_p,
            )
        })
        .collect()
}

fn parse_path(d: &str) -> Vec<Vec<(f32, f32)>> {
    let toks = tokenize(d);
    let mut polys: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut i = 0usize;
    let mut cmd = 'M';

    let mut num = |i: &mut usize| -> f32 {
        let v = toks.get(*i).and_then(|t| t.parse::<f32>().ok()).unwrap_or(0.0);
        *i += 1;
        v
    };

    while i < toks.len() {
        let t = &toks[i];
        if t.len() == 1 && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            cmd = t.chars().next().unwrap();
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                if !cur.is_empty() {
                    cur.push(start);
                    polys.push(std::mem::take(&mut cur));
                }
                x = start.0;
                y = start.1;
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        match cmd.to_ascii_uppercase() {
            'M' => {
                let (mut nx, mut ny) = (num(&mut i), num(&mut i));
                if rel {
                    nx += x;
                    ny += y;
                }
                if !cur.is_empty() {
                    polys.push(std::mem::take(&mut cur));
                }
                cur.push((nx, ny));
                x = nx;
                y = ny;
                start = (nx, ny);
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let (mut nx, mut ny) = (num(&mut i), num(&mut i));
                if rel {
                    nx += x;
                    ny += y;
                }
                cur.push((nx, ny));
                x = nx;
                y = ny;
            }
            'H' => {
                let mut nx = num(&mut i);
                if rel {
                    nx += x;
                }
                cur.push((nx, y));
                x = nx;
            }
            'V' => {
                let mut ny = num(&mut i);
                if rel {
                    ny += y;
                }
                cur.push((x, ny));
                y = ny;
            }
            'A' => {
                let (rx, ry, rot) = (num(&mut i), num(&mut i), num(&mut i));
                let large = num(&mut i) != 0.0;
                let sweep = num(&mut i) != 0.0;
                let (mut nx, mut ny) = (num(&mut i), num(&mut i));
                if rel {
                    nx += x;
                    ny += y;
                }
                cur.extend(arc_points(x, y, rx, ry, rot, large, sweep, nx, ny));
                x = nx;
                y = ny;
            }
            'C' => {
                let (mut x1, mut y1) = (num(&mut i), num(&mut i));
                let (mut x2, mut y2) = (num(&mut i), num(&mut i));
                let (mut nx, mut ny) = (num(&mut i), num(&mut i));
                if rel {
                    x1 += x;
                    y1 += y;
                    x2 += x;
                    y2 += y;
                    nx += x;
                    ny += y;
                }
                for k in 1..=12 {
                    let s = k as f32 / 12.0;
                    let a = (1.0 - s).powi(3);
                    let b = 3.0 * (1.0 - s).powi(2) * s;
                    let c = 3.0 * (1.0 - s) * s * s;
                    let dd = s * s * s;
                    cur.push((
                        a * x + b * x1 + c * x2 + dd * nx,
                        a * y + b * y1 + c * y2 + dd * ny,
                    ));
                }
                x = nx;
                y = ny;
            }
            'Q' => {
                let (mut x1, mut y1) = (num(&mut i), num(&mut i));
                let (mut nx, mut ny) = (num(&mut i), num(&mut i));
                if rel {
                    x1 += x;
                    y1 += y;
                    nx += x;
                    ny += y;
                }
                for k in 1..=12 {
                    let s = k as f32 / 12.0;
                    let a = (1.0 - s) * (1.0 - s);
                    let b = 2.0 * (1.0 - s) * s;
                    let c = s * s;
                    cur.push((a * x + b * x1 + c * nx, a * y + b * y1 + c * ny));
                }
                x = nx;
                y = ny;
            }
            _ => i += 1,
        }
    }
    if !cur.is_empty() {
        polys.push(cur);
    }
    polys
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 16] = [
        Icon::Home, Icon::Accounts, Icon::Device, Icon::Settings, Icon::Activity,
        Icon::Monkey, Icon::Scan, Icon::Refresh, Icon::Plus, Icon::Play, Icon::Stop,
        Icon::Minimize, Icon::Maximize, Icon::Restore, Icon::Close, Icon::Warn,
    ];

    fn ascii(icon: Icon) -> String {
        let polys = shapes(icon);
        let n = 26;
        let mut grid = vec![vec!['.'; n]; n];
        for poly in polys {
            for w in poly.windows(2) {
                let (a, b) = (w[0], w[1]);
                let steps = 40;
                for s in 0..=steps {
                    let t = s as f32 / steps as f32;
                    let x = a.0 + (b.0 - a.0) * t;
                    let y = a.1 + (b.1 - a.1) * t;
                    let (gx, gy) = (x.round() as i32, y.round() as i32);
                    if (0..n as i32).contains(&gx) && (0..n as i32).contains(&gy) {
                        grid[gy as usize][gx as usize] = '#';
                    }
                }
            }
        }
        grid.iter().map(|r| r.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn every_icon_has_ink() {
        for icon in ALL {
            let polys = shapes(icon);
            assert!(!polys.is_empty(), "{icon:?} parsed to nothing");
            let points: usize = polys.iter().map(|p| p.len()).sum();
            assert!(points >= 2, "{icon:?} parsed to {points} points");
        }
    }

    #[test]
    fn bounding_boxes() {
        for icon in ALL {
            let polys = shapes(icon);
            let mut minx = f32::INFINITY;
            let mut maxx = f32::NEG_INFINITY;
            let mut miny = f32::INFINITY;
            let mut maxy = f32::NEG_INFINITY;
            for p in polys {
                for (x, y) in p {
                    minx = minx.min(*x);
                    maxx = maxx.max(*x);
                    miny = miny.min(*y);
                    maxy = maxy.max(*y);
                }
            }
            println!(
                "{icon:?}: x {minx:.2}..{maxx:.2}  y {miny:.2}..{maxy:.2}  polys={}",
                polys.len()
            );
            assert!(minx > -1.0 && maxx < 25.0 && miny > -1.0 && maxy < 25.0, "{icon:?} out of the 24 grid");
            assert!(minx.is_finite() && maxx.is_finite() && miny.is_finite() && maxy.is_finite());
        }
    }

    #[test]
    fn print_all() {
        for icon in ALL {
            println!("=== {icon:?} ({} polylines) ===", shapes(icon).len());
            println!("{}", ascii(icon));
        }
    }
}
