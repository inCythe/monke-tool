//! Test: one client on a screen of its own, which Monke shows on a page
//! (`Inside.kt`). The screen belongs to a helper process (`InsideHelper.kt`)
//! that runs as Android's system user: on a screen owned by a normal app,
//! Android 10 sends Roblox's own activities back to the main screen.

use crate::clients::{Rect, installed, place_script};
use crate::device;
use crate::model::Config;

/// The extra screen, about as many dp high as the phone's own.
const WIDTH: i32 = 1280;
const HEIGHT: i32 = 720;
/// AppCloner's title bar (48 dp) at the 213 dpi `Inside.kt` asks for.
const TITLE: i32 = 64;

/// Shell function: the numbers of the screens this package has activities on.
const SCREENS_FN: &str = r#"d() { dumpsys activity activities 2>/dev/null | awk -v p="u0 $1/" '/^ *Display #/ { n = $2; gsub(/[^0-9]/, "", n) } /Hist +#/ && index($0, p) && !(n in seen) { seen[n]; print n }' | sort -n | tr '\n' ' ' | sed 's/ $//'; }"#;

pub fn helper_script(apk: &str, secret: &str, uid: i32) -> Result<String, String> {
    if apk.contains('\'') || secret.is_empty() || !secret.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("bad helper arguments".into());
    }
    Ok(format!(
        "(CLASSPATH='{apk}' setsid app_process /system/bin com.monke.tool.InsideHelper root {secret} {uid} </dev/null >{LOG} 2>&1 &); true"
    ))
}

const LOG: &str = "/data/local/tmp/monke_inside.log";

fn wait_until_there(pkg: &str) -> String {
    format!(r#"i=0; while [ $i -lt 30 ]; do W=$(d {pkg}); [ -n "$W" ] && [ -n "$(pidof {pkg})" ] && break; sleep 0.5; i=$((i+1)); done"#)
}

/// Close the client on the main screen, then open Roblox on screen `display`.
pub fn open_script(cfg: &Config, package: &str, display: i32) -> String {
    let pkg = package.trim();
    let place = if pkg == "com.roblox.client" { "true".into() } else { place_script(pkg, Rect { l: 0, t: TITLE, r: WIDTH, b: HEIGHT }) };
    format!(
        r#"{}; {}; {place}; {}; E=$(am start --display {display} -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n "$A" 2>&1 | grep -iE "error|exception" | head -c 200 | tr '\n' ' '); {SCREENS_FN}; {}; echo "SAID $E"; echo "ON $W""#,
        device::kill_script(cfg, pkg),
        device::wait_dead_task_script(pkg),
        device::launcher_step(pkg),
        wait_until_there(pkg),
    )
}

pub fn join_script(package: &str, display: i32, link: &str) -> String {
    let pkg = package.trim();
    format!(
        r#"E=$(am start --display {display} -a android.intent.action.VIEW -n {pkg}/{} -d "{link}" 2>&1 | grep -iE "error|exception" | head -c 200 | tr '\n' ' '); {SCREENS_FN}; sleep 1; {}; echo "SAID $E"; echo "ON $W""#,
        crate::model::ROBLOX_ACTIVITY,
        wait_until_there(pkg),
    )
}

/// Force-stop is only without the usual guard while the client is on its own
/// screen and nowhere else: then it is not the app in front of the main one.
pub fn close_script(cfg: &Config, package: &str, display: i32) -> String {
    let pkg = package.trim();
    format!(
        r#"{SCREENS_FN}; W=$(d {pkg}); if [ {display} != 0 ] && [ "$W" = "{display}" ]; then am force-stop {pkg} >/dev/null 2>&1; else {}; fi; {}; [ -n "$(pidof {pkg})" ] && echo "ALIVE {pkg}"; true"#,
        device::kill_script(cfg, pkg),
        device::wait_pids_gone_script(&[pkg.to_string()]),
    )
}

/// "screens|what Android said", from what a script printed.
fn answer(out: &str) -> String {
    let line = |mark: &str| out.lines().find_map(|l| l.trim().strip_prefix(mark)).unwrap_or("").trim().to_string();
    format!("{}|{}", line("ON"), line("SAID").replace('|', "/"))
}

pub fn open(cfg: &Config, pkg: &str, display: i32) -> Result<String, String> {
    device::run_client_action(&open_script(cfg, pkg, display)).map(|o| answer(&o))
}

pub fn join(cfg: &Config, pkg: &str, display: i32) -> Result<String, String> {
    let account = cfg.accounts.iter().find(|a| a.package_or_default() == pkg).ok_or("nobody is signed in to this client")?;
    let link = crate::model::parse_target(&cfg.effective_server(account));
    if link.is_empty() {
        return Err("no place is set in Settings".into());
    }
    device::run_client_action(&join_script(pkg, display, &link)).map(|o| answer(&o))
}

/// Other clients open "before|after" the close.
pub fn close(cfg: &Config, pkg: &str, display: i32) -> Result<String, String> {
    let others = || crate::clients::open_now(cfg).map(|v| v.iter().filter(|p| *p != pkg).count());
    let before = others()?;
    device::run_client_action(&close_script(cfg, pkg, display))?;
    // Android takes the others along a moment later, if it does.
    std::thread::sleep(std::time::Duration::from_secs(4));
    Ok(format!("{before}|{}", others()?))
}

/// "screens|last words of the helper".
pub fn look(cfg: &Config, pkg: &str) -> Result<String, String> {
    if !installed(cfg).iter().any(|p| p == pkg) {
        return Err("this client is not on the phone".into());
    }
    let script = format!(r#"{SCREENS_FN}; echo "ON $(d {pkg})"; echo "SAID $(tail -n 3 {LOG} 2>/dev/null | tr '\n' ' ' | head -c 300)""#);
    device::run_on_this_device_timeout(&script, 15).map(|o| answer(&o))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(script: &str, dump: &str) -> String {
        let full = format!("dumpsys() {{ printf '%s' '{dump}'; }}; pidof() {{ :; }}; am() {{ echo \"am $1 $2\"; }}; {script}");
        // `am` inside the scripts is silenced; let it speak here.
        let full = full.replace(" >/dev/null 2>&1", "");
        let out = std::process::Command::new("sh").args(["-c", &full]).output().unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn dump(main: &str, own: &str) -> String {
        let row = |p: &str| if p.is_empty() { String::new() } else { format!("    Running activities (most recent first):\n      TaskRecord{{1 #9 A={p}}}\n        Run #0: ActivityRecord{{2 u0 {p}/x t9}}\n    * Hist #0: ActivityRecord{{2 u0 {p}/com.roblox.client.ActivityNativeMain t9}}\n    * Hist #1: ActivityRecord{{3 u0 {p}/x t9}}\n") };
        format!("ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)\nDisplay #0 (activities from top to bottom):\n  Stack #1: type=standard\n{}\n ResumedActivity: ActivityRecord{{4 u0 com.monke.tool/.MainActivity t1}}\nDisplay #12 (activities from top to bottom):\n{}\nActivityStackSupervisor state:\n  topDisplayFocusedStack=x\n", row(main), row(own))
    }

    #[test]
    fn finds_the_screen_a_client_is_on() {
        let s = format!("{SCREENS_FN}; d free.nokaA");
        assert_eq!(phone(&s, &dump("", "free.nokaA")), "12");
        assert_eq!(phone(&s, &dump("free.nokaA", "")), "0");
        assert_eq!(phone(&s, &dump("free.nokaA", "free.nokaA")), "0 12");
        assert_eq!(phone(&s, &dump("free.nokaAB", "free.nokaB")), "");
    }

    /// Without the guard only if the client is on its own screen alone.
    #[test]
    fn a_client_on_the_main_screen_is_closed_through_the_guard() {
        let cfg: Config = serde_json::from_str("{}").unwrap();
        // The guard is replaced by a word; its own tests are in device.rs.
        let guard = device::kill_script(&cfg, "free.nokaA");
        let s = close_script(&cfg, "free.nokaA", 12).replace(&guard, "echo GUARD");
        assert_eq!(phone(&s, &dump("", "free.nokaA")), "am force-stop free.nokaA");
        for (main, own) in [("free.nokaA", ""), ("free.nokaA", "free.nokaA"), ("", "")] {
            assert_eq!(phone(&s, &dump(main, own)), "GUARD", "{main:?} {own:?}");
        }
    }

    #[test]
    fn scripts_parse_and_answers_are_read() {
        let cfg: Config = serde_json::from_str("{}").unwrap();
        for s in [
            open_script(&cfg, "free.nokaA", 12),
            join_script("free.nokaA", 12, "roblox://placeId=1&linkCode=abc"),
            close_script(&cfg, "free.nokaA", 12),
            helper_script("/data/app/x==/base.apk", "ab12", 10123).unwrap(),
        ] {
            let out = std::process::Command::new("sh").args(["-n", "-c", &s]).output().unwrap();
            assert!(out.status.success(), "{}\n{s}", String::from_utf8_lossy(&out.stderr));
        }
        assert!(helper_script("/x'; reboot; '", "ab12", 1).is_err());
        assert!(helper_script("/x", "a b", 1).is_err());
        assert_eq!(answer("x\nSAID Error: a|b\nON 12\n"), "12|Error: a/b");
        assert_eq!(answer("SAID \nON \n"), "|");
    }
}
