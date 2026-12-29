//! Copies of the clients' own log files, safe to hand to someone else.
//!
//! Roblox writes one file per start to `files/appData/logs`. They hold login
//! tickets and tokens, so nothing leaves Monke's folder before [`scrub`].

use crate::cloner::{own_file, package_name, root, save_as};

/// Files per client, newest first: the one before a restart matters most.
const FILES: usize = 4;
/// Of each file, its end.
const MAX_BYTES: usize = 6_000_000;

/// From the first of these words on, the rest of a line is left out.
pub(crate) const SECRETS: [&str; 15] = [
    "ticket", "joinscripturl", "roblosecurity", "_|warning", "token", "accesscode", "access_code", "linkcode", "api/webhooks/", "authorization",
    "bearer ", "cookie", "password", "secret", "api_key",
];

fn scrub(line: &str) -> String {
    // Same length in bytes, so a place in it is one in the line.
    let low = line.to_ascii_lowercase();
    match SECRETS.iter().filter_map(|s| low.find(s).map(|at| at + s.len())).min() {
        Some(end) if end < line.trim_end().len() => format!("{} [left out by Monke]", &line[..end]),
        _ => line.to_string(),
    }
}

fn copy_script(pkg: &str, to: &str) -> String {
    format!(
        r#"O='{to}'; rm -rf "$O"; mkdir -p "$O"; ls -t /data/data/{pkg}/files/appData/logs/*.log /data/user/[1-9]*/{pkg}/files/appData/logs/*.log /storage/emulated/0/Android/data/{pkg}/files/appData/logs/*.log 2>/dev/null | grep -v CrashHandler | head -n {FILES} | while read -r f; do tail -c {MAX_BYTES} "$f" > "$O/${{f##*/}}"; done; chown -R "$(stat -c %u:%g "${{O%/*}}")" "$O"; ls "$O" | wc -l"#
    )
}

/// Puts the client's newest logs into the folder `to` of Monke. How many.
pub fn collect(pkg: &str, to: &str) -> Result<usize, String> {
    own_file(to, "cache/")?;
    if !package_name(pkg) || to.contains('\'') {
        return Err("this is not a client".into());
    }
    let out = root(&copy_script(pkg, to), 60)?;
    clean(to).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(to);
    })?;
    out.trim().lines().last().and_then(|n| n.trim().parse().ok()).ok_or_else(|| "the phone did not answer".into())
}

/// A running client keeps writing to its file, so that one is emptied and stays.
fn clear_script(pkgs: &[&str]) -> String {
    format!(
        r#"N=0; for p in {}; do H=""; for i in $(pidof $p); do H="$H $(ls -l /proc/$i/fd 2>/dev/null)"; done; for f in /data/data/$p/files/appData/logs/*.log /data/user/[1-9]*/$p/files/appData/logs/*.log /storage/emulated/0/Android/data/$p/files/appData/logs/*.log; do [ -f "$f" ] || continue; case "$H" in *"${{f##*/}}"*) : > "$f";; *) rm -f "$f";; esac && N=$((N+1)); done; done; echo "$N""#,
        pkgs.join(" ")
    )
}

/// Deletes the log files of these clients. How many.
pub fn clear(pkgs: &[&str]) -> Result<usize, String> {
    if pkgs.is_empty() || !pkgs.iter().all(|p| package_name(p)) {
        return Err("this is not a client".into());
    }
    let out = root(&clear_script(pkgs), 60)?;
    out.trim().lines().last().and_then(|n| n.trim().parse().ok()).ok_or_else(|| "the phone did not answer".into())
}

fn clean(dir: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("the logs could not be read: {e}");
    for f in std::fs::read_dir(dir).map_err(fail)? {
        let path = f.map_err(fail)?.path();
        let raw = std::fs::read(&path).map_err(fail)?;
        // A file emptied while Roblox had it open begins with a hole.
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_start_matches('\0');
        // Cut off in the middle, a line may start behind the word that marks it.
        let whole = if raw.len() >= MAX_BYTES { text.split_once('\n').map_or("", |(_, rest)| rest) } else { text };
        let safe: String = whole.lines().map(|l| scrub(l) + "\n").collect();
        std::fs::write(&path, safe).map_err(fail)?;
    }
    Ok(())
}

/// Copies Monke's `zip` to `Download/Monke Logs/<name>.zip`.
pub fn save(zip: &str, name: &str) -> Result<(), String> {
    save_as(zip, "Download/Monke Logs", &format!("{name}.zip"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_left_out_and_the_rest_stays() {
        for (line, keeps) in [
            (r#"1,2,3,6 [FLog::U] doTeleport: joinScriptUrl https://x/Join.ashx?ticketVersion=2&ticket={"UserId":SECRET"#, "doTeleport: joinScriptUrl"),
            (r#"{"metadata":{"redemptionToken":"SECRET","sessionId":"SECRET"}}"#, "redemptionToken"),
            (".ROBLOSECURITY=_|WARNING:-DO-NOT|_SECRET", ".ROBLOSECURITY"),
            ("[Script] https://discord.com/api/webhooks/1/SECRET", "discord.com/api/webhooks/"),
            ("Authorization: Bearer SECRET", "Authorization"),
            ("place 5 privateServerLinkCode=SECRET", "privateServerLinkCode"),
        ] {
            let out = scrub(line);
            assert!(out.contains(keeps) && !out.contains("SECRET"), "{out}");
        }
        for line in [
            "2026-12-21T18:18:13.100Z,139.7,455f1d50,6,Info [DFLog::NetworkClient] Connection accepted from 128.116.33.33|55890",
            "2026-12-21T18:18:13.100Z,139.0,455f1d50,6 [FLog::Output] ! Joining game 'f9b1f63e' place 8349889591 at 10.47.1.81",
            "2026-12-21T18:18:13.100Z,135.3,455f1d50,6 [FLog::Network] Sending disconnect with reason: 279",
            "2026-12-21T18:18:13.100Z,134.6,b8ec9d50,6 [FLog::U] doTeleport: ticket ",
            "İ ü 日本",
        ] {
            assert_eq!(scrub(line), line);
        }
    }

    #[test]
    fn clearing_takes_only_the_logs_of_the_chosen_clients() {
        let dir = std::env::temp_dir().join(format!("monke-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = dir.to_string_lossy().replace('\\', "/");
        let file = |pkg: &str, name: &str| {
            let logs = dir.join(format!("data/data/{pkg}/files/appData/logs"));
            std::fs::create_dir_all(&logs).unwrap();
            std::fs::write(logs.join(name), "text").unwrap();
            logs.join(name)
        };
        let (old, open, other) = (file("free.nokaA", "1_last.log"), file("free.nokaA", "2 b_last.log"), file("free.nokaB", "1_last.log"));
        let keep = file("free.nokaA", "settings.json");
        std::fs::create_dir_all(dir.join("proc/77")).unwrap();
        // Stands in for `ls -l /proc/77/fd`: the newest file is open.
        let script = clear_script(&["free.nokaA", "free.nokaC"])
            .replace("pidof $p", "echo 77")
            .replace("ls -l /proc/$i/fd", "echo '5 -> /data/2 b_last.log'")
            .replace("/data/data/$p", &format!("{at}/data/data/$p"))
            .replace("/data/user", "/nowhere")
            .replace("/storage/", "/nowhere/");
        let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2", "{}", String::from_utf8_lossy(&out.stderr));
        assert!(!old.exists() && other.exists() && keep.exists());
        assert_eq!(std::fs::read(&open).unwrap(), b"");
        // What Roblox then writes lands behind a hole.
        std::fs::create_dir_all(dir.join("copy")).unwrap();
        std::fs::write(dir.join("copy/a.log"), b"\0\0\0line\n").unwrap();
        clean(&format!("{at}/copy")).unwrap();
        assert_eq!(std::fs::read(dir.join("copy/a.log")).unwrap(), b"line\n");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(clear(&[]).is_err() && clear(&["a;reboot"]).is_err());
    }

    #[test]
    fn the_newest_logs_are_copied_without_secrets() {
        let dir = std::env::temp_dir().join(format!("monke-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = dir.to_string_lossy().replace('\\', "/");
        let logs = dir.join("data/data/free.nokaA/files/appData/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::create_dir_all(dir.join("cache")).unwrap();
        for n in 0..6u64 {
            let p = logs.join(format!("0.751_{n}_last.log"));
            std::fs::write(&p, format!("start {n}\nticket=SECRET\nend\n")).unwrap();
            let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + n * 100);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(time).unwrap();
        }
        std::fs::write(logs.join("0.751_CrashHandler_last.log"), "x").unwrap();
        let to = format!("{at}/cache/A");
        let script = copy_script("free.nokaA", &to);
        assert!(script.len() < 1000);
        let script = script.replace("/data/data", &format!("{at}/data/data")).replace("/data/user", "/nowhere").replace("/storage/", "/nowhere/");
        let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "4", "{}", String::from_utf8_lossy(&out.stderr));
        clean(&to).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&to).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["0.751_2_last.log", "0.751_3_last.log", "0.751_4_last.log", "0.751_5_last.log"]);
        assert_eq!(std::fs::read_to_string(format!("{to}/0.751_5_last.log")).unwrap(), "start 5\nticket [left out by Monke]\nend\n");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(collect("free.nokaA", "/data/data/other.app/cache/x").is_err());
        assert!(collect("a;reboot", "/data/data/com.monke.tool/cache/logs/A").is_err());
    }
}
