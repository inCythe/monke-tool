//! The Roblox clients installed on this phone, signed in or not, and which ones
//! are open.
use crate::device::{self, run_script};
use crate::model::Config;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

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
    fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Every app that opens Roblox links the way the Roblox client does. Then a line
/// for each one that is certainly not made with AppCloner, whose classes only its
/// clones carry: `ASTRAL <package>` for our own floating clones (the AppCloner project),
/// `PLAIN <package>` for the rest. What can't be read gets no line and counts as
/// AppCloner's.
const FIND: &str = r#"L=$( { cmd package query-activities --brief -a android.intent.action.VIEW -d roblox://placeId=1 2>/dev/null | grep -oE '[A-Za-z0-9_.]+/[A-Za-z0-9_.]*ActivityProtocolLaunch' | cut -d/ -f1; pm list packages 2>/dev/null | sed 's/^package://' | grep -E '^(free\.noka[A-Z]|com\.roblox\.client)$'; } | sort -u); echo "$L"; for p in $L; do D=$(dumpsys package $p 2>/dev/null); case "$D" in *com.applisto.appcloner*) ;; *astral.floating.FloatingWindow*) echo "ASTRAL $p";; *"Package [$p]"*) echo "PLAIN $p";; esac; done; true"#;

fn packages_in(out: &str) -> Vec<String> {
    let ok = |p: &str| p.contains('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
    let mut v: Vec<String> = out.lines().map(str::trim).filter(|l| ok(l)).map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

/// Who decides where a client's window is on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    /// The client fills its screen by itself.
    Plain = 0,
    /// AppCloner, with its title bar inside the window.
    AppCloner = 1,
    /// Our own floating clone, with its title bar above the window.
    Astral = 2,
}

/// The kinds [`FIND`] told apart.
fn kinds_in(out: &str) -> Vec<(String, Window)> {
    out.lines()
        .filter_map(|l| match l.trim().split_once(' ')? {
            ("PLAIN", p) => Some((p.to_string(), Window::Plain)),
            ("ASTRAL", p) => Some((p.to_string(), Window::Astral)),
            _ => None,
        })
        .collect()
}

static KINDS: Mutex<Vec<(String, Window)>> = Mutex::new(Vec::new());

/// AppCloner's until the phone was asked.
pub fn window_of(package: &str) -> Window {
    let p = package.trim();
    if p == "com.roblox.client" {
        return Window::Plain;
    }
    KINDS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(x, _)| x == p).map_or(Window::AppCloner, |(_, w)| *w)
}

static FOUND: Cached<Vec<String>> = Cached::new();

/// A client was installed or removed: the next look asks the phone again.
pub fn forget() {
    FOUND.clear();
}

/// The clients the phone has.
pub fn found(cfg: &Config) -> Vec<String> {
    FOUND
        .get(Duration::from_secs(60), || {
            let out = run_script(cfg, &cfg.pad_code, FIND).ok()?;
            let v = packages_in(&out);
            if v.is_empty() {
                return None;
            }
            *KINDS.lock().unwrap_or_else(|e| e.into_inner()) = kinds_in(&out);
            Some(v)
        })
        .unwrap_or_default()
}

/// Installed clients and those of the accounts, sorted, so each keeps its place.
pub fn installed(cfg: &Config) -> Vec<String> {
    let mut all = found(cfg);
    all.extend(cfg.accounts.iter().map(|a| a.package_or_default().to_string()));
    all.sort();
    all.dedup();
    all
}

/// Whether `package` may be removed: `Ok(false)` when it is no client the phone
/// has, so it can only be gone already. An account goes with its client
/// ([`device::Uninstalled`]), so one that has an account stays.
fn may_uninstall(package: &str, clients: &[String], cfg: &Config) -> Result<bool, String> {
    if package == "com.monke.tool" || packages_in(package) != [package] {
        return Err("this is not a Roblox client".into());
    }
    if let Some(a) = cfg.accounts.iter().find(|a| a.package_or_default().trim() == package) {
        return Err(format!("{} is signed in to it now. Log out first.", a.username));
    }
    Ok(clients.iter().any(|c| c == package))
}

/// Removes a client nobody is signed in to from the phone, with its data.
pub fn uninstall(cfg: &Config, package: &str) -> Result<(), String> {
    let out = if may_uninstall(package, &found(cfg), cfg)? {
        device::run_client_action(&device::uninstall_script(package)).and_then(|o| device::uninstall_result(&o))
    } else {
        match device::is_installed(package) {
            Some(false) => Ok(()),
            Some(true) => Err("this is not a Roblox client".into()),
            None => Err("the phone did not answer. Try again.".into()),
        }
    };
    forget();
    out
}

/// Shell step that rewrites a settings file of a closed client: without the lines
/// that match `drop`, with those that the shell code `add` prints. `first` runs
/// before it and can read the old file `$F`.
fn set_prefs(package: &str, file: &str, first: &str, drop: &str, add: &str) -> String {
    let p = package.trim();
    format!(
        r#"D=/data/data/{p}/shared_prefs; F=$D/{file}.xml; if [ -d /data/data/{p} ] && [ -z "$(pidof {p})" ]; then O=$(stat -c %u:%g /data/data/{p}); [ -d $D ] || {{ mkdir $D; chown $O $D; chmod 771 $D; }}; [ -f $F.bak ] && mv -f $F.bak $F; {first} N=$F.monke; {{ echo "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>"; echo '<map>'; [ -f $F ] && grep -vE '{drop}|^<\?xml|^ *<map */?>$|^ *</map>$' $F; {add} echo '</map>'; }} > $N; if [ -f $F ]; then cat $N > $F; rm -f $N; else mv $N $F; chown $O $F; chmod 660 $F; restorecon -R $D 2>/dev/null; fi; fi; true"#
    )
}

/// Makes a closed AppCloner clone fill a `w` x `h` screen. It reads its window
/// position from these settings when the client starts, and writes them back
/// while it runs, so this only works between closing and opening it. Its title
/// bar takes the top of the window; Monke makes the screen that much higher and
/// cuts it off (`ClientScreen` in `Screens.kt`).
fn fill_script(package: &str, w: i32, h: i32) -> String {
    set_prefs(
        package,
        &format!("{}_preferences", package.trim()),
        r#"T=$(grep -oE '<[a-z]+ name="app_cloner_current_window_left"' $F 2>/dev/null | head -1 | cut -d' ' -f1 | tr -d '<'); [ -z "$T" ] && T=int;"#,
        r#"name="app_cloner_(current|original)_window_(left|top|right|bottom)""#,
        &format!(r#"for w in current original; do for v in left=0 top=0 right={w} bottom={h}; do echo "    <$T name=\"app_cloner_${{w}}_window_${{v%=*}}\" value=\"${{v#*=}}\" />"; done; done;"#),
    )
}

/// The same for a floating Astral clone: its own full screen, which leaves only
/// its title bar at the top.
fn full_script(package: &str) -> String {
    set_prefs(package, "astral_floating", "", r#"name="full""#, r#"echo '    <boolean name="full" value="true" />';"#)
}

/// Makes a client with its own screen fill it, else nothing to do. It
/// runs right after the client was closed, so it first waits (max 3 s) for the
/// process to end: a client that still runs is not changed.
pub fn place_step(package: &str) -> String {
    let p = package.trim();
    let Some(s) = crate::screens::of(p) else {
        return "true".into();
    };
    let fill = match window_of(p) {
        Window::Plain => return "true".into(),
        Window::AppCloner => fill_script(p, s.w, s.h),
        Window::Astral => full_script(p),
    };
    format!(r#"i=0; while [ $i -lt 15 ] && [ -n "$(pidof {p})" ]; do sleep 0.2; i=$((i+1)); done; [ -n "$(pidof {p})" ] && echo "NOT_PLACED {p}"; {fill}"#)
}

/// Every app's own windows, the front one first: `WIN package screen l,t,r,b`.
/// Title bars and menus are windows of another type and left out.
const WINDOWS: &str = r#"dumpsys window windows 2>/dev/null | awk 'function out() { if (base && !hid && p != "" && n != "" && f != "") print "WIN " p " " n " " f; base = hid = 0; p = n = f = "" } /^ *Window #/ { out() } { if (match($0, / mDisplayId=[0-9]+/)) n = substr($0, RSTART + 12, RLENGTH - 12); if (match($0, / package=[A-Za-z0-9_.]+/)) p = substr($0, RSTART + 9, RLENGTH - 9); if ($0 ~ /ty=BASE_APPLICATION/) base = 1; if ($0 ~ /mHasSurface=false/) hid = 1; if (f == "" && match($0, / (mFrame|frame)=\[-?[0-9]+,-?[0-9]+\]\[-?[0-9]+,-?[0-9]+\]/)) { f = substr($0, RSTART, RLENGTH); sub(/^[^\[]*\[/, "", f); sub(/\]\[/, ",", f); sub(/\]/, "", f) } } END { out() }'"#;

fn windows_in(out: &str, screen: impl Fn(&str) -> Option<i32>) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    for l in out.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let ["WIN", p, n, frame] = w[..] else { continue };
        if screen(p).is_some_and(|s| n == s.to_string()) && !v.iter().any(|(x, _)| x == p) {
            v.push((p.to_string(), frame.to_string()));
        }
    }
    v
}

/// Where the clients' windows really are on their screens: (package, "l,t,r,b").
pub fn windows(cfg: &Config) -> Vec<(String, String)> {
    let out = run_script(cfg, &cfg.pad_code, WINDOWS).unwrap_or_default();
    windows_in(&out, |p| crate::screens::of(p).map(|s| s.number))
}

/// Which clients are on the phone as a real app, not only as a leftover
/// background service: they have a process and activities. With the screens
/// those are on. Unless it must be `fresh`, a dump the state check made in the
/// last 3 s is good enough: each one holds up the whole system for a moment.
fn open_script(pkgs: &[String], fresh: bool) -> String {
    let old = if fresh { -1 } else { 3 };
    format!(
        r#"F=/data/local/tmp/.monke_act; d() {{ if [ -s $F ] && [ $(( $(date +%s) - $(stat -c %Y $F 2>/dev/null || echo 0) )) -le {old} ]; then cat $F; else dumpsys activity activities 2>/dev/null; fi; }}; A=$(d | awk '/^ *Display #/ {{ n = $2; gsub(/[^0-9]/, "", n) }} /Hist +#/ {{ for (i = 1; i < NF; i++) if ($i == "u0") {{ split($(i+1), a, "/"); k = a[1] " " n; if (!(k in seen)) {{ seen[k]; print k " " }} }} }}'); for p in {}; do W=$(echo "$A" | grep -F "$p " | grep "^$p " | cut -d' ' -f2 | tr '\n' ' '); [ -n "$W" ] && [ -n "$(pidof $p)" ] && echo "OPEN $p $W"; done; echo DONE"#,
        pkgs.join(" ")
    )
}

/// One installed client.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub pkg: String,
    pub open: bool,
    /// On the phone's own screen, although Monke has one for it.
    pub outside: bool,
}

fn open_in(out: &str) -> Vec<(String, bool)> {
    out.lines()
        .filter_map(|l| l.strip_prefix("OPEN "))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            Some((words.next()?.to_string(), words.any(|n| n == "0")))
        })
        .collect()
}

fn open_among(cfg: &Config, all: &[String], fresh: bool) -> Result<Vec<(String, bool)>, String> {
    let out = run_script(cfg, &cfg.pad_code, &open_script(all, fresh))?;
    if !out.contains("DONE") {
        return Err("the open clients could not be read".into());
    }
    Ok(open_in(&out))
}

/// Every installed client, at most a few seconds old.
pub fn overview(cfg: &Config) -> Vec<Seen> {
    static OPEN: Cached<Vec<(String, bool)>> = Cached::new();
    static SEEN: AtomicU64 = AtomicU64::new(0);
    let all = installed(cfg);
    // Something was opened or closed since: the buttons must not lag behind.
    let now = device::client_changes();
    let fresh = SEEN.swap(now, Ordering::SeqCst) != now;
    let age = if fresh { Duration::ZERO } else { Duration::from_secs(5) };
    let open = OPEN.get(age, || open_among(cfg, &all, fresh).ok()).unwrap_or_default();
    all.into_iter()
        .map(|pkg| {
            let on_main = open.iter().find(|(p, _)| *p == pkg).map(|(_, m)| *m);
            Seen { open: on_main.is_some(), outside: on_main == Some(true) && crate::screens::of(&pkg).is_some(), pkg }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_appcloner_clones_have_a_title_bar() {
        let out = "com.roblox.client\nfree.nokaA\nfree.nokaB\nPLAIN com.roblox.client\nPLAIN free.nokaB\n";
        assert_eq!(packages_in(out), ["com.roblox.client", "free.nokaA", "free.nokaB"]);
        assert_eq!(kinds_in(out), [("com.roblox.client".to_string(), Window::Plain), ("free.nokaB".to_string(), Window::Plain)]);
        assert_eq!((window_of("free.neverAsked"), window_of("com.roblox.client")), (Window::AppCloner, Window::Plain));
    }

    /// Runs the real script with a made-up phone: A is from AppCloner, B is not, C can't be read,
    /// and one is our own floating clone.
    #[test]
    fn find_script_tells_the_clones_apart() {
        let phone = r#"cmd() { echo "  free.nokaA/com.roblox.client.ActivityProtocolLaunch"; echo "  astral.floatA/com.roblox.client.ActivityProtocolLaunch"; }; pm() { printf 'package:free.nokaA\npackage:free.nokaB\npackage:free.nokaC\npackage:other.app\n'; }; dumpsys() { case $2 in free.nokaA) echo "Package [free.nokaA] (1)"; echo "free.nokaA/com.applisto.appcloner.classes.DefaultProvider";; free.nokaB) echo "Package [free.nokaB] (2)";; astral.floatA) echo "astral.floatA/astral.floating.FloatingWindow:"; echo "Package [astral.floatA] (3)";; esac; }; "#;
        let Ok(o) = std::process::Command::new("sh").arg("-c").arg(format!("{phone}{FIND}")).output() else { return };
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        assert_eq!(packages_in(&out), ["astral.floatA", "free.nokaA", "free.nokaB", "free.nokaC"], "{out}");
        assert_eq!(kinds_in(&out), [("astral.floatA".to_string(), Window::Astral), ("free.nokaB".to_string(), Window::Plain)], "{out}");
    }

    #[test]
    fn only_clients_without_an_account_can_be_removed() {
        let mut cfg = Config::default();
        cfg.accounts = vec![crate::model::Account { username: "Someone".into(), package: "free.nokaB".into(), ..Default::default() }];
        let clients = ["free.nokaA", "free.nokaB", "com.monke.tool"].map(String::from);
        assert_eq!(may_uninstall("free.nokaA", &clients, &cfg), Ok(true));
        assert_eq!(may_uninstall("free.nokaC", &clients, &cfg), Ok(false));
        assert!(may_uninstall("free.nokaB", &clients, &cfg).unwrap_err().contains("Someone"));
        for bad in ["com.monke.tool", "", "free.nokaA; reboot", "free.nokaA\nfree.nokaA", " free.nokaA"] {
            assert!(may_uninstall(bad, &clients, &cfg).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_forgotten_list_is_read_again() {
        let c: Cached<u8> = Cached::new();
        let hour = Duration::from_secs(3600);
        assert_eq!((c.get(hour, || Some(1)), c.get(hour, || Some(2))), (Some(1), Some(1)));
        c.clear();
        // The last client is gone: nothing found must not bring the old list back.
        assert_eq!((c.get(hour, || None), c.get(hour, || Some(3))), (None, Some(3)));
    }

    #[test]
    fn clients_are_found_by_what_they_open() {
        let out = "free.nokaB\nfree.nokaA\nfree.nokaA\ncom.roblox.client\nerror: no such thing\n";
        assert_eq!(packages_in(out), ["com.roblox.client", "free.nokaA", "free.nokaB"]);
    }

    #[test]
    fn open_clients_are_told_with_their_screens() {
        let row = |p: &str| format!("    * Hist #0: ActivityRecord{{2 u0 {p}/com.roblox.client.ActivityNativeMain t9}}\n    * Hist #1: ActivityRecord{{3 u0 {p}/x t9}}\n");
        let dump = format!("Display #0 (activities from top to bottom):\n{}{}Display #12 (activities from top to bottom):\n{}", row("com.monke.tool"), row("free.nokaB"), row("free.nokaA"));
        // C only has its background service, AB is another app.
        let pkgs = ["free.nokaA", "free.nokaB", "free.nokaC", "free.noka"].map(String::from);
        let script = format!("dumpsys() {{ printf '%s' '{dump}'; }}; pidof() {{ echo 1; }}; {}", open_script(&pkgs, true));
        let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let out = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.contains("DONE"));
        assert_eq!(open_in(&out), [("free.nokaA".to_string(), false), ("free.nokaB".to_string(), true)]);
    }

    /// Runs the real script on Android 10's and on a newer way to write it.
    #[test]
    fn the_games_own_window_is_found() {
        let win = |n: u32, id: u32, p: &str, title: &str, ty: &str, frame: &str, surface: bool| {
            format!("  Window #{n} Window{{ab{n} u0 {title}}}:\n    mDisplayId={id} stackId=7 mSession=Session{{1}}\n    mOwnerUid=10101 mShowToOwnerOnly=true package={p} appop=NONE\n    mAttrs={{(0,85)(1280x720) gr=TOP LEFT ty={ty} fmt=TRANSLUCENT}}\n    Requested w=1280 h=720 mLayoutSeq=9\n    mHasSurface={surface} isReadyForDisplay()=true\n{frame}\n")
        };
        let old = |f: &str| format!("    Frames: containing=[0,0][1280,805] parent=[0,0][1280,805]\n        display=[1,1][9,9]\n    mFrame={f} last=[3,3][4,4]");
        let new = |f: &str| format!("    Frames: parent=[0,0][1280,805] display=[1,1][9,9] frame={f} last=[3,3][4,4] insetsChanged=false");
        let dump = [
            "WINDOW MANAGER WINDOWS (dumpsys window windows)\n".to_string(),
            win(9, 12, "astral.floatA", "Title bar", "APPLICATION", &old("[0,0][1280,85]"), true),
            win(8, 12, "astral.floatA", "astral.floatA/x.Splash", "BASE_APPLICATION", &old("[5,5][6,6]"), false),
            win(7, 12, "astral.floatA", "astral.floatA/x.Game", "BASE_APPLICATION", &old("[0,85][1280,805]"), true),
            win(6, 13, "free.other", "free.other/x.Game", "BASE_APPLICATION", &new("[-4,30][700,400]"), true),
            win(5, 0, "free.outside", "free.outside/x.Game", "BASE_APPLICATION", &new("[0,0][1600,900]"), true),
            "\n  mGlobalConfiguration={1.0 ?mcc}\n".to_string(),
        ]
        .concat();
        let script = format!("dumpsys() {{ cat <<'END'\n{dump}\nEND\n}}; {WINDOWS}");
        let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let out = String::from_utf8_lossy(&out.stdout).to_string();
        let on = |p: &str| match p {
            "astral.floatA" => Some(12),
            "free.other" => Some(13),
            _ => Some(14),
        };
        assert_eq!(windows_in(&out, on), [("astral.floatA".to_string(), "0,85,1280,805".to_string()), ("free.other".to_string(), "-4,30,700,400".to_string())], "{out}");
    }

    #[test]
    fn an_astral_clone_is_set_to_its_full_screen() {
        let dir = std::env::temp_dir().join(format!("monke-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("astral.floatA/shared_prefs/astral_floating.xml");
        std::fs::create_dir_all(dir.join("astral.floatA")).unwrap();
        let run = || {
            let script = full_script("astral.floatA").replace("/data/data", &dir.to_string_lossy().replace('\\', "/")).replace("$(pidof astral.floatA)", "");
            let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            std::fs::read_to_string(&file).unwrap()
        };
        let head = "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n";
        let full = "    <boolean name=\"full\" value=\"true\" />\n</map>\n";
        assert_eq!(run(), format!("{head}{full}"), "never opened before");
        std::fs::write(&file, format!("{head}    <int name=\"x\" value=\"16\" />\n    <boolean name=\"full\" value=\"false\" />\n</map>\n")).unwrap();
        assert_eq!(run(), format!("{head}    <int name=\"x\" value=\"16\" />\n{full}"), "its window keeps its place");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs the real script on a folder that looks like the phone's.
    #[test]
    fn filling_the_screen_keeps_the_other_settings() {
        let dir = std::env::temp_dir().join(format!("monke-place-{}", std::process::id()));
        let root = dir.to_string_lossy().replace('\\', "/");
        let run = |files: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("free.nokaA")).unwrap();
            for (name, text) in files {
                std::fs::create_dir_all(dir.join("free.nokaA/shared_prefs")).unwrap();
                std::fs::write(dir.join("free.nokaA/shared_prefs").join(name), text).unwrap();
            }
            let script = fill_script("free.nokaA", 1280, 720).replace("/data/data", &root).replace("$(pidof free.nokaA)", "");
            let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let text = std::fs::read_to_string(dir.join("free.nokaA/shared_prefs/free.nokaA_preferences.xml")).unwrap();
            assert!(!dir.join("free.nokaA/shared_prefs/free.nokaA_preferences.xml.monke").exists());
            assert_eq!((text.matches("<map>").count(), text.matches("</map>").count(), text.matches("<?xml").count()), (1, 1, 1), "{text}");
            assert_eq!(text.matches("_window_").count(), 8, "{text}");
            assert!(text.contains(r#"name="app_cloner_current_window_left" value="0" />"#) && text.contains(r#"name="app_cloner_original_window_bottom" value="720" />"#), "{text}");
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
}
