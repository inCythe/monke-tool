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
}

/// Every app that opens Roblox links the way the Roblox client does. Then a line
/// `PLAIN <package>` for each one that is certainly not made with AppCloner: only
/// those clones carry its classes, and only they draw a title bar. What can't be
/// read gets no line and counts as having one.
const FIND: &str = r#"L=$( { cmd package query-activities --brief -a android.intent.action.VIEW -d roblox://placeId=1 2>/dev/null | grep -oE '[A-Za-z0-9_.]+/[A-Za-z0-9_.]*ActivityProtocolLaunch' | cut -d/ -f1; pm list packages 2>/dev/null | sed 's/^package://' | grep -E '^(free\.noka[A-Z]|com\.roblox\.client)$'; } | sort -u); echo "$L"; for p in $L; do D=$(dumpsys package $p 2>/dev/null); case "$D" in *com.applisto.appcloner*) ;; *"Package [$p]"*) echo "PLAIN $p";; esac; done; true"#;

fn packages_in(out: &str) -> Vec<String> {
    let ok = |p: &str| p.contains('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
    let mut v: Vec<String> = out.lines().map(str::trim).filter(|l| ok(l)).map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

/// The packages without a title bar, from the output of [`FIND`].
fn plain_in(out: &str) -> Vec<String> {
    out.lines().filter_map(|l| l.trim().strip_prefix("PLAIN ")).map(String::from).collect()
}

/// The packages [`FIND`] last saw without a title bar.
static PLAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether this client draws AppCloner's title bar. Yes until the phone was asked.
pub fn has_title_bar(package: &str) -> bool {
    let p = package.trim();
    p != "com.roblox.client" && !PLAIN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|x| x == p)
}

/// Installed clients, sorted, so each keeps its place.
pub fn installed(cfg: &Config) -> Vec<String> {
    static FOUND: Cached<Vec<String>> = Cached::new();
    let mut all = FOUND
        .get(Duration::from_secs(60), || {
            let out = run_script(cfg, &cfg.pad_code, FIND).ok()?;
            let v = packages_in(&out);
            if v.is_empty() {
                return None;
            }
            *PLAIN.lock().unwrap_or_else(|e| e.into_inner()) = plain_in(&out);
            Some(v)
        })
        .unwrap_or_default();
    all.extend(cfg.accounts.iter().map(|a| a.package_or_default().to_string()));
    all.sort();
    all.dedup();
    all
}

/// Shell step that makes a closed clone fill a `w` x `h` screen. AppCloner reads
/// its window position from these settings when the client starts, and writes
/// them back while it runs, so this only works between closing and opening it.
/// Its title bar takes the top of the window; Monke makes the screen that much
/// higher and cuts it off (`ClientScreen.bar` in `Screens.kt`).
fn fill_script(package: &str, w: i32, h: i32) -> String {
    let p = package.trim();
    format!(
        r#"D=/data/data/{p}/shared_prefs; F=$D/{p}_preferences.xml; if [ -d /data/data/{p} ] && [ -z "$(pidof {p})" ]; then O=$(stat -c %u:%g /data/data/{p}); [ -d $D ] || {{ mkdir $D; chown $O $D; chmod 771 $D; }}; [ -f $F.bak ] && mv -f $F.bak $F; T=$(grep -oE '<[a-z]+ name="app_cloner_current_window_left"' $F 2>/dev/null | head -1 | cut -d' ' -f1 | tr -d '<'); [ -z "$T" ] && T=int; N=$F.monke; {{ echo "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>"; echo '<map>'; [ -f $F ] && grep -vE 'name="app_cloner_(current|original)_window_(left|top|right|bottom)"|^<\?xml|^ *<map */?>$|^ *</map>$' $F; for w in current original; do for v in left=0 top=0 right={w} bottom={h}; do echo "    <$T name=\"app_cloner_${{w}}_window_${{v%=*}}\" value=\"${{v#*=}}\" />"; done; done; echo '</map>'; }} > $N; if [ -f $F ]; then cat $N > $F; rm -f $N; else mv $N $F; chown $O $F; chmod 660 $F; restorecon -R $D 2>/dev/null; fi; fi; true"#
    )
}

/// [`fill_script`] for a client with its own screen, else nothing to do. It
/// runs right after the client was closed, so it first waits (max 3 s) for the
/// process to end: a client that still runs is not changed.
pub fn place_step(package: &str) -> String {
    let p = package.trim();
    // Clients without AppCloner's window fill their screen by themselves.
    let Some(s) = crate::screens::of(p).filter(|_| has_title_bar(p)) else {
        return "true".into();
    };
    format!(r#"i=0; while [ $i -lt 15 ] && [ -n "$(pidof {p})" ]; do sleep 0.2; i=$((i+1)); done; [ -n "$(pidof {p})" ] && echo "NOT_PLACED {p}"; {}"#, fill_script(p, s.w, s.h))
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
        assert_eq!(plain_in(out), ["com.roblox.client", "free.nokaB"]);
        assert!(has_title_bar("free.neverAsked") && !has_title_bar("com.roblox.client"));
    }

    /// Runs the real script with a made-up phone: A is from AppCloner, B is not, C can't be read.
    #[test]
    fn find_script_tells_the_clones_apart() {
        let phone = r#"cmd() { echo "  free.nokaA/com.roblox.client.ActivityProtocolLaunch"; }; pm() { printf 'package:free.nokaA\npackage:free.nokaB\npackage:free.nokaC\npackage:other.app\n'; }; dumpsys() { case $2 in free.nokaA) echo "Package [free.nokaA] (1)"; echo "free.nokaA/com.applisto.appcloner.classes.DefaultProvider";; free.nokaB) echo "Package [free.nokaB] (2)";; esac; }; "#;
        let Ok(o) = std::process::Command::new("sh").arg("-c").arg(format!("{phone}{FIND}")).output() else { return };
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        assert_eq!(packages_in(&out), ["free.nokaA", "free.nokaB", "free.nokaC"], "{out}");
        assert_eq!(plain_in(&out), ["free.nokaB"], "{out}");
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
