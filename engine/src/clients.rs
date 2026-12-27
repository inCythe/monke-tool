//! The Roblox clients installed on this phone, signed in or not: where their
//! windows go and which ones are open.
use crate::device::{self, run_script};
use crate::model::{Config, DeviceMode};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Width of the panel at the right edge, in dp. `Panel.kt` uses the same.
const PANEL_DP: i32 = 150;
const PANEL_NARROW_DP: i32 = 36;
/// Status bar.
const BAR_DP: i32 = 24;
/// The title bar AppCloner draws above a client, measured on a screenshot.
const TITLE_DP: i32 = 48;
/// Two rows, so each window keeps some height below its title bar, and as many
/// columns as the clients need. A ninth client shares a place.
const ROWS: usize = 2;
const MAX_COLUMNS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub w: i32,
    pub h: i32,
    pub dpi: i32,
}

impl Screen {
    fn px(&self, dp: i32) -> i32 {
        (dp * self.dpi + 80) / 160
    }

    /// From `wm size` and `wm density`; an override wins over the real panel.
    pub fn parse(text: &str, landscape: bool) -> Option<Self> {
        let last = |name: &str| text.lines().filter(|l| l.contains(name)).next_back()?.split(':').nth(1).map(str::trim);
        let (a, b) = last("size")?.split_once('x')?;
        let (a, b): (i32, i32) = (a.parse().ok()?, b.parse().ok()?);
        let dpi: i32 = last("density")?.parse().ok()?;
        let (w, h) = if landscape { (a.max(b), a.min(b)) } else { (a, b) };
        (w >= 320 && h >= 320 && dpi >= 60).then_some(Screen { w, h, dpi })
    }
}

/// Content areas for `clients` windows, row by row, left of the panel. Each
/// leaves room above it for its title bar.
pub fn places(s: Screen, panel_dp: i32, clients: usize) -> Vec<Rect> {
    let bar = s.px(BAR_DP);
    let title = s.px(TITLE_DP);
    let (rows, columns) = (ROWS as i32, clients.div_ceil(ROWS).clamp(2, MAX_COLUMNS) as i32);
    let line = |row: i32| bar + (s.h - bar) * row / rows;
    let side = |column: i32| (s.w - s.px(panel_dp)) * column / columns;
    (0..rows)
        .flat_map(|row| (0..columns).map(move |c| (row, c)))
        .map(|(row, c)| Rect { l: side(c), t: line(row) + title, r: side(c + 1), b: line(row + 1) })
        .collect()
}

fn panel_dp(cfg: &Config) -> i32 {
    match (cfg.panel, cfg.panel_narrow) {
        (false, _) => 0,
        (true, true) => PANEL_NARROW_DP,
        (true, false) => PANEL_DP,
    }
}

/// A value that is read again once it is older than `age`.
struct Cached<T>(Mutex<Option<(Instant, T)>>);

impl<T: Clone> Cached<T> {
    const fn new() -> Self {
        Cached(Mutex::new(None))
    }
    fn get(&self, age: Duration, read: impl FnOnce() -> Option<T>) -> Option<T> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref().is_none_or(|(at, _)| at.elapsed() >= age) {
            // A failed read keeps the last answer.
            if let Some(v) = read() {
                *g = Some((Instant::now(), v));
            }
        }
        g.as_ref().map(|(_, v)| v.clone())
    }
}

/// Every app that opens Roblox links the way the Roblox client does.
const FIND: &str = r#"cmd package query-activities --brief -a android.intent.action.VIEW -d roblox://placeId=1 2>/dev/null | grep -oE '[A-Za-z0-9_.]+/[A-Za-z0-9_.]*ActivityProtocolLaunch' | cut -d/ -f1; pm list packages 2>/dev/null | sed 's/^package://' | grep -E '^(free\.noka[A-Z]|com\.roblox\.client)$'; true"#;

fn packages_in(out: &str) -> Vec<String> {
    let ok = |p: &str| p.contains('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
    let mut v: Vec<String> = out.lines().map(str::trim).filter(|l| ok(l)).map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

/// Installed clients, sorted, so each keeps its place.
pub fn installed(cfg: &Config) -> Vec<String> {
    static FOUND: Cached<Vec<String>> = Cached::new();
    let mut all = FOUND
        .get(Duration::from_secs(60), || {
            let v = packages_in(&run_script(cfg, &cfg.pad_code, FIND).ok()?);
            (!v.is_empty()).then_some(v)
        })
        .unwrap_or_default();
    all.extend(cfg.accounts.iter().map(|a| a.package_or_default().to_string()));
    all.sort();
    all.dedup();
    all
}

/// Clients with a floating window. The plain Roblox app has none.
fn floating(all: Vec<String>) -> Vec<String> {
    all.into_iter().filter(|p| p != "com.roblox.client").collect()
}

fn screen(cfg: &Config) -> Option<Screen> {
    static SCREEN: Cached<Screen> = Cached::new();
    SCREEN.get(Duration::from_secs(15), || {
        Screen::parse(&run_script(cfg, &cfg.pad_code, "wm size; wm density").ok()?, cfg.landscape)
    })
}

/// The place of every client; empty when Monke should not arrange them.
pub fn plan(cfg: &Config) -> HashMap<String, Rect> {
    if !cfg.auto_layout || cfg.device_mode != DeviceMode::LocalShell {
        return HashMap::new();
    }
    let Some(screen) = screen(cfg) else { return HashMap::new() };
    let clients = floating(installed(cfg));
    let places = places(screen, panel_dp(cfg), clients.len());
    clients.into_iter().zip(places.into_iter().cycle()).collect()
}

/// Shell step that tells a closed client where to open. AppCloner reads its
/// window position from these settings when the client starts, and writes them
/// back while it runs, so this only works between closing and opening it.
pub fn place_script(package: &str, r: Rect) -> String {
    let p = package.trim();
    format!(
        r#"D=/data/data/{p}/shared_prefs; F=$D/{p}_preferences.xml; if [ -d /data/data/{p} ] && [ -z "$(pidof {p})" ]; then O=$(stat -c %u:%g /data/data/{p}); [ -d $D ] || {{ mkdir $D; chown $O $D; chmod 771 $D; }}; [ -f $F.bak ] && mv -f $F.bak $F; T=$(grep -oE '<[a-z]+ name="app_cloner_current_window_left"' $F 2>/dev/null | head -1 | cut -d' ' -f1 | tr -d '<'); [ -z "$T" ] && T=int; N=$F.monke; {{ echo "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>"; echo '<map>'; [ -f $F ] && grep -vE 'name="app_cloner_(current|original)_window_(left|top|right|bottom)"|^<\?xml|^ *<map */?>$|^ *</map>$' $F; for w in current original; do for v in left={l} top={t} right={r} bottom={b}; do echo "    <$T name=\"app_cloner_${{w}}_window_${{v%=*}}\" value=\"${{v#*=}}\" />"; done; done; echo '</map>'; }} > $N; if [ -f $F ]; then cat $N > $F; rm -f $N; else mv $N $F; chown $O $F; chmod 660 $F; restorecon -R $D 2>/dev/null; fi; fi; true"#,
        l = r.l,
        t = r.t,
        r = r.r,
        b = r.b,
    )
}

/// [`place_script`] for this client's place, or nothing to do. It runs right
/// after the client was closed, so it first waits (max 3 s) for the process to
/// end: a client that still runs is not placed.
pub fn place_step(cfg: &Config, package: &str) -> String {
    let p = package.trim();
    plan(cfg).get(p).map_or_else(
        || "true".into(),
        |r| format!(r#"i=0; while [ $i -lt 15 ] && [ -n "$(pidof {p})" ]; do sleep 0.2; i=$((i+1)); done; [ -n "$(pidof {p})" ] && echo "NOT_PLACED {p}"; {}"#, place_script(p, *r)),
    )
}

/// Which clients are on the phone as a real app, not only as a leftover
/// background service: they have a process and a task.
fn open_script(pkgs: &[String]) -> String {
    format!(
        r#"A=$(dumpsys activity activities 2>/dev/null | grep -oE 'u0 [A-Za-z0-9_.]+/' | sort -u); for p in {}; do [ -n "$(pidof $p)" ] && case "$A" in *"u0 $p/"*) echo "OPEN $p";; esac; done; echo DONE"#,
        pkgs.join(" ")
    )
}

fn open_among(cfg: &Config, all: &[String]) -> Result<Vec<String>, String> {
    let out = run_script(cfg, &cfg.pad_code, &open_script(all))?;
    if !out.contains("DONE") {
        return Err("the open clients could not be read".into());
    }
    Ok(out.lines().filter_map(|l| l.strip_prefix("OPEN ")).map(|p| p.trim().to_string()).collect())
}

/// The open clients, read now.
pub fn open_now(cfg: &Config) -> Result<Vec<String>, String> {
    open_among(cfg, &installed(cfg))
}

/// `(package, open)` for every installed client, at most a few seconds old.
pub fn overview(cfg: &Config) -> Vec<(String, bool)> {
    static OPEN: Cached<Vec<String>> = Cached::new();
    static SEEN: AtomicU64 = AtomicU64::new(0);
    let all = installed(cfg);
    // Something was opened or closed since: the buttons must not lag behind.
    let now = device::client_changes();
    let age = if SEEN.swap(now, Ordering::SeqCst) == now { Duration::from_millis(2500) } else { Duration::ZERO };
    let open = OPEN.get(age, || open_among(cfg, &all).ok()).unwrap_or_default();
    all.into_iter().map(|p| (p.clone(), open.contains(&p))).collect()
}

struct Window {
    pkg: String,
    frame: Rect,
    /// Not known to be hidden.
    visible: bool,
}

const WINDOWS: &str = r#"dumpsys window windows 2>/dev/null | grep -E "Window #|mFrame=| frame=|isReadyForDisplay|isVisible=""#;

/// The windows that belong to an app, front to back.
fn windows(dump: &str) -> Vec<Window> {
    let mut out: Vec<Window> = Vec::new();
    for part in dump.split("Window #").skip(1) {
        let (title, rest) = part.split_once('\n').unwrap_or((part, ""));
        let pkg = title.split("u0 ").nth(1).and_then(|r| r.split_once('/')).map(|(p, _)| p).filter(|p| !p.contains(' '));
        let frame = rest.find("mFrame=[").or_else(|| rest.find(" frame=[")).and_then(|at| {
            let mut n = rest[at..].split(['[', ',', ']']).filter(|s| !s.is_empty()).skip(1).map_while(|s| s.trim().parse().ok());
            Some(Rect { l: n.next()?, t: n.next()?, r: n.next()?, b: n.next()? })
        });
        if let (Some(pkg), Some(frame)) = (pkg, frame) {
            let hidden = rest.contains("isReadyForDisplay()=false") || rest.contains("isVisible=false");
            out.push(Window { pkg: pkg.into(), frame, visible: !hidden });
        }
    }
    out
}

/// The biggest window of every package.
fn frames(dump: &str) -> HashMap<String, Rect> {
    let mut out: HashMap<String, Rect> = HashMap::new();
    let area = |r: &Rect| i64::from(r.r - r.l) * i64::from(r.b - r.t);
    for w in windows(dump) {
        if out.get(&w.pkg).is_none_or(|old| area(&w.frame) > area(old)) {
            out.insert(w.pkg, w.frame);
        }
    }
    out
}

/// The client whose window covers the place of the panel, like a maximised one.
/// A window of the layout never does, also not one opened for a narrower panel
/// or none: those are at most half as wide as the screen.
fn over_panel(dump: &str, clients: &[String], screen: Screen, panel_dp: i32) -> Option<(String, Rect)> {
    let mid = screen.w - screen.px(panel_dp) / 2;
    windows(dump)
        .into_iter()
        .find(|w| w.visible && clients.contains(&w.pkg) && w.frame.l < mid && w.frame.r > mid && w.frame.r - w.frame.l > screen.w * 11 / 20)
        .map(|w| (w.pkg, w.frame))
}

/// An overlay is always drawn above every app, so to be below a client the
/// panel has to go away.
fn covers_panel(cfg: &Config) -> Result<Option<(String, Rect)>, String> {
    let open: Vec<String> = overview(cfg).into_iter().filter(|(_, open)| *open).map(|(p, _)| p).collect();
    if open.is_empty() {
        return Ok(None);
    }
    let screen = screen(cfg).ok_or("the screen size could not be read")?;
    Ok(over_panel(&run_script(cfg, &cfg.pad_code, WINDOWS)?, &open, screen, panel_dp(cfg)))
}

/// Whether the panel is hidden, over several reads (one a second). A client that
/// starts fills the screen for a moment before it takes its place; going by one
/// read, the panel blinked each time.
pub struct PanelCover {
    hidden_by: Option<(String, Rect)>,
    /// Reads in a row that say otherwise, and the client they name.
    against: (u32, String),
}

impl PanelCover {
    const HIDE_AFTER: u32 = 4;
    const SHOW_AFTER: u32 = 2;

    pub const fn new() -> Self {
        Self { hidden_by: None, against: (0, String::new()) }
    }

    pub fn hidden_by(&self) -> Option<&(String, Rect)> {
        self.hidden_by.as_ref()
    }

    /// True if the panel now goes away or comes back.
    fn read(&mut self, by: Option<(String, Rect)>) -> bool {
        if by.is_some() == self.hidden_by.is_some() {
            self.against.0 = 0;
            return false;
        }
        let who = by.as_ref().map(|b| b.0.clone()).unwrap_or_default();
        if self.against.1 != who {
            self.against = (0, who);
        }
        self.against.0 += 1;
        if self.against.0 < if by.is_some() { Self::HIDE_AFTER } else { Self::SHOW_AFTER } {
            return false;
        }
        self.against.0 = 0;
        self.hidden_by = by;
        true
    }

    /// Look at the phone once. A failed read says nothing, and neither do the
    /// windows while a client is being opened or closed.
    pub fn look(&mut self, cfg: &Config) -> bool {
        let busy = device::client_turn_taken();
        match covers_panel(cfg) {
            Ok(by) if !busy && !device::client_turn_taken() => self.read(by),
            _ => false,
        }
    }
}

/// The title bar may or may not be part of the window.
fn in_place(f: Rect, r: Rect, title: i32) -> bool {
    let near = |a: i32, b: i32| (a - b).abs() <= 30;
    near(f.l, r.l) && near(f.r, r.r) && near(f.b, r.b) && (near(f.t, r.t) || near(f.t, r.t - title))
}

/// Open clients whose window is not in its place. A restart moves them.
pub fn misplaced(cfg: &Config) -> Result<Vec<String>, String> {
    let plan = plan(cfg);
    if plan.is_empty() {
        return Err("the screen size could not be read".into());
    }
    let dump = run_script(cfg, &cfg.pad_code, WINDOWS)?;
    let title = screen(cfg).map_or(0, |s| s.px(TITLE_DP));
    let mut off: Vec<String> = frames(&dump)
        .into_iter()
        .filter(|(p, f)| plan.get(p).is_some_and(|r| !in_place(*f, *r, title)))
        .map(|(p, _)| p)
        .collect();
    off.sort();
    Ok(off)
}

/// Write every closed client's place now, so it is right however it is opened.
fn place_closed(cfg: &Config) {
    let steps: Vec<String> = plan(cfg).iter().map(|(p, r)| place_script(p, *r)).collect();
    if !steps.is_empty() {
        let _ = run_script(cfg, &cfg.pad_code, &format!("{}; true", steps.join("; ")));
    }
}

/// The clients among `off` that no account belongs to.
fn signed_out(cfg: &Config, off: Vec<String>) -> Vec<String> {
    off.into_iter().filter(|p| !cfg.accounts.iter().any(|a| a.package_or_default() == p)).collect()
}

/// When monitoring starts. Clients with an account get their place when they
/// are launched; this does the others, which monitoring never opens. `restart`
/// reopens those that are open in the wrong place. Returns what went wrong.
pub fn arrange_others(cfg: &Config, restart: bool, stop: &AtomicBool) -> Vec<String> {
    if plan(cfg).is_empty() {
        return Vec::new();
    }
    place_closed(cfg);
    if !restart {
        return Vec::new();
    }
    let off = match misplaced(cfg) {
        Ok(off) => signed_out(cfg, off),
        Err(e) => return vec![e],
    };
    off.iter()
        .take_while(|_| !stop.load(Ordering::Relaxed))
        .filter_map(|p| device::run_client_action(&device::open_signed_out_script(cfg, p)).err().map(|e| format!("{p}: {e}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Screen = Screen { w: 1600, h: 900, dpi: 267 };

    #[test]
    fn corners_leave_room_for_title_bars_and_the_panel() {
        for (screen, panel) in [(S, PANEL_DP), (S, 0), (S, PANEL_NARROW_DP), (Screen { w: 1280, h: 720, dpi: 240 }, PANEL_DP), (Screen { w: 2400, h: 1080, dpi: 420 }, PANEL_DP)] {
            let [a, b, c, d] = places(screen, panel, 4)[..] else { panic!("four places") };
            let (bar, title) = (screen.px(BAR_DP), screen.px(TITLE_DP));
            let right = screen.w - screen.px(panel);
            assert_eq!((a.l, a.r, b.r, c.l, d.r), (0, b.l, right, 0, right));
            assert!(a.t >= bar + title, "status bar and title bar");
            assert!(c.t - a.b >= title && d.t - b.b >= title, "title bar of the lower row");
            assert_eq!((c.b, d.b), (screen.h, screen.h));
            for r in [a, b, c, d] {
                assert!(r.r - r.l > screen.w / 4 && r.b - r.t > screen.h / 4, "{r:?}");
            }
        }
        assert_eq!(places(S, 0, 1)[0], Rect { l: 0, t: 120, r: 800, b: 470 });
        assert_eq!(places(S, 0, 4)[3], Rect { l: 800, t: 550, r: 1600, b: 900 });
    }

    #[test]
    fn more_clients_get_more_columns_that_do_not_overlap() {
        let title = S.px(TITLE_DP);
        for (n, places_for) in [(5, 6), (6, 6), (7, 8), (9, 8)] {
            let all = places(S, PANEL_DP, n);
            assert_eq!(all.len(), places_for);
            assert_eq!((all[0].t, all[places_for / 2 - 1].r), (all[1].t, S.w - S.px(PANEL_DP)), "row by row");
            for (i, a) in all.iter().enumerate() {
                assert!(a.t - title >= S.px(BAR_DP) && a.b <= S.h && a.b - a.t > 2 * title, "{a:?}");
                for b in &all[i + 1..] {
                    // With their title bars.
                    let apart = a.r <= b.l || b.r <= a.l || a.b <= b.t - title || b.b <= a.t - title;
                    assert!(apart, "{a:?} and {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_window_counts_as_in_place_with_or_without_its_title_bar() {
        let title = S.px(TITLE_DP);
        for r in places(S, PANEL_DP, 4).into_iter().chain(places(S, PANEL_DP, 6)) {
            assert!(in_place(r, r, title) && in_place(Rect { t: r.t - title, ..r }, r, title));
            // Where 0.6.5 and older put it.
            assert!(!in_place(Rect { t: r.t - 40, ..r }, r, title));
            assert!(!in_place(Rect { r: r.r + 60, ..r }, r, title));
        }
    }

    #[test]
    fn screen_uses_the_override_and_the_orientation() {
        let text = "Physical size: 1080x1920\nOverride size: 900x1600\nPhysical density: 320\nOverride density: 267\n";
        assert_eq!(Screen::parse(text, true), Some(S));
        let plain = "Physical size: 720x1280\nPhysical density: 240";
        assert_eq!(Screen::parse(plain, true), Some(Screen { w: 1280, h: 720, dpi: 240 }));
        assert_eq!(Screen::parse(plain, false).unwrap().w, 720);
        assert_eq!(Screen::parse("", true), None);
    }

    #[test]
    fn clients_are_found_by_what_they_open() {
        let out = "free.nokaB\nfree.nokaA\nfree.nokaA\ncom.roblox.client\nerror: no such thing\n";
        assert_eq!(packages_in(out), ["com.roblox.client", "free.nokaA", "free.nokaB"]);
        assert_eq!(floating(packages_in(out)), ["free.nokaA", "free.nokaB"]);
    }

    /// Runs the real script on a folder that looks like the phone's.
    #[test]
    fn placing_a_client_keeps_its_other_settings() {
        let dir = std::env::temp_dir().join(format!("monke-place-{}", std::process::id()));
        let root = dir.to_string_lossy().replace('\\', "/");
        let run = |files: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("free.nokaA")).unwrap();
            for (name, text) in files {
                std::fs::create_dir_all(dir.join("free.nokaA/shared_prefs")).unwrap();
                std::fs::write(dir.join("free.nokaA/shared_prefs").join(name), text).unwrap();
            }
            let script = place_script("free.nokaA", Rect { l: 1, t: 80, r: 700, b: 470 }).replace("/data/data", &root).replace("$(pidof free.nokaA)", "");
            let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let text = std::fs::read_to_string(dir.join("free.nokaA/shared_prefs/free.nokaA_preferences.xml")).unwrap();
            assert!(!dir.join("free.nokaA/shared_prefs/free.nokaA_preferences.xml.monke").exists());
            assert_eq!((text.matches("<map>").count(), text.matches("</map>").count(), text.matches("<?xml").count()), (1, 1, 1), "{text}");
            assert_eq!(text.matches("_window_").count(), 8, "{text}");
            assert!(text.contains(r#"name="app_cloner_current_window_left" value="1" />"#) && text.contains(r#"name="app_cloner_original_window_bottom" value="470" />"#), "{text}");
            text
        };
        const F: &str = "free.nokaA_preferences.xml";
        // A title bar above the screen edge is a negative number.
        let old = "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n    <string name=\"note\">two\nlines</string>\n    <int name=\"app_cloner_current_window_top\" value=\"-12\" />\n    <boolean name=\"keep\" value=\"true\" />\n</map>\n";
        let text = run(&[(F, old)]);
        assert!(text.contains("two\nlines</string>") && text.contains(r#"<boolean name="keep" value="true" />"#) && !text.contains("-12"));
        run(&[]);
        run(&[(F, "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map />\n")]);
        let floats = run(&[(F, "<map>\n    <float name=\"app_cloner_current_window_left\" value=\"3.0\" />\n</map>\n")]);
        assert_eq!(floats.matches("<float ").count(), 8, "keeps the type it finds");
        let restored = run(&[(F, "<map>\n"), ("free.nokaA_preferences.xml.bak", old)]);
        assert!(restored.contains("keep"), "the backup is the good copy while it exists");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_clients_without_an_account_are_reopened() {
        let mut cfg = Config::default();
        cfg.accounts.push(crate::model::Account { package: "free.nokaA".into(), ..Default::default() });
        let off = vec!["free.nokaA".to_string(), "free.nokaC".to_string()];
        assert_eq!(signed_out(&cfg, off), ["free.nokaC"]);
    }

    #[test]
    fn a_maximised_client_covers_the_panel() {
        let win = |pkg: &str, f: Rect, more: &str| {
            format!("  Window #1 Window{{a1 u0 {pkg}/com.roblox.client.ActivityNativeMain}}:\n    mHasSurface=true isReadyForDisplay()=true mWindowRemovalAllowed=false\n    Frames: parent=[0,0][1600,900] display=[0,0][1600,900] frame=[{},{}][{},{}] last=[0,0][0,0] insetsChanged=false\n    isOnScreen=true\n    isVisible=true\n{more}", f.l, f.t, f.r, f.b)
        };
        let on = ["free.nokaA", "free.nokaB", "free.nokaC", "free.nokaD"].map(String::from);
        let full = Rect { l: 0, t: 40, r: 1600, b: 900 };
        // No layout does, also when the panel got wider since.
        for panel in [PANEL_DP, PANEL_NARROW_DP, 0] {
            let dump: String = on.iter().zip(places(S, panel, 4)).map(|(p, r)| win(p, r, "")).collect();
            assert_eq!(windows(&dump).len(), 4);
            assert_eq!(over_panel(&dump, &on, S, PANEL_DP), None);
            assert_eq!(over_panel(&(dump + &win("free.nokaB", full, "")), &on, S, PANEL_DP), Some(("free.nokaB".into(), full)));
        }
        // Minimised or behind another app, not a client, or the older format.
        assert_eq!(over_panel(&win("free.nokaA", full, "").replace("isVisible=true", "isVisible=false"), &on, S, PANEL_DP), None);
        assert_eq!(over_panel(&win("free.nokaA", full, "").replace("Display()=true", "Display()=false"), &on, S, PANEL_DP), None);
        assert_eq!(over_panel(&win("com.monke.tool", full, ""), &on, S, PANEL_DP), None);
        let old = "  Window #2 Window{a1 u0 free.nokaA/x}:\n    mFrame=[0,40][1600,900] last=[0,0][0,0]\n";
        assert_eq!(over_panel(old, &on, S, PANEL_DP), Some(("free.nokaA".into(), full)));
    }

    #[test]
    fn the_panel_does_not_blink() {
        let full = Rect { l: 0, t: 40, r: 1600, b: 900 };
        let by = |c: &str| (c != "-").then(|| (format!("free.noka{c}"), full));
        // `h` / `s`: hidden or shown after that read.
        let run = |reads: &str| {
            let mut p = PanelCover::new();
            reads.split(' ').map(|c| { p.read(by(c)); if p.hidden_by().is_some() { 'h' } else { 's' } }).collect::<String>()
        };
        assert_eq!(run("A - A A A - A A"), "ssssssss", "a client that starts");
        assert_eq!(run("A A B B B - -"), "sssssss", "two that start one after the other");
        assert_eq!(run("A A A A A - A - - -"), "ssshhhhhss", "maximised, one odd read, restored");
        let mut p = PanelCover::new();
        assert_eq!(["A", "A", "A", "A", "A"].map(|c| p.read(by(c))), [false, false, false, true, false], "one line in Activity");
    }

    #[test]
    fn frames_take_the_main_window_of_each_app() {
        let dump = "  Window #7 Window{a1 u0 free.nokaA/com.roblox.client.ActivityNativeMain}:\n    mFrame=[0,80][725,470] last=[0,0][0,0]\n  Window #6 Window{a2 u0 PopupWindow:77}:\n    mFrame=[0,0][1600,900] last=\n  Window #5 Window{a3 u0 free.nokaA/x}:\n    mFrame=[0,0][10,10]\n  Window #4 Window{b1 u0 free.nokaB/y}:\n    Frames: parent=[0,0][1600,900] display=[0,0][1,1] frame=[-5,40][700,470] last=[1,1][2,2]\n";
        let f = frames(dump);
        assert_eq!(f["free.nokaA"], Rect { l: 0, t: 80, r: 725, b: 470 });
        assert_eq!(f["free.nokaB"], Rect { l: -5, t: 40, r: 700, b: 470 });
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn client_scripts_parse() {
        for s in [FIND.to_string(), open_script(&["free.nokaA".into()]), place_script("free.nokaA", Rect { l: 0, t: 0, r: 1, b: 1 })] {
            let out = std::process::Command::new("sh").args(["-n", "-c", &s]).output().unwrap();
            assert!(out.status.success(), "{}\n{s}", String::from_utf8_lossy(&out.stderr));
        }
    }
}
