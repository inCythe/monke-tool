//! What the Client Cloner needs root for: finding APKs to clone from, and
//! copying, installing and keeping finished clones. The clones are made in
//! Kotlin (`CloneBuild.kt`).
use crate::clients;
use crate::device;
use crate::model::Config;
use std::sync::Mutex;

/// For 160 MB on slow storage.
const COPY_SECS: u64 = 600;
const INSTALL_SECS: u64 = 600;
/// clones.json is a small text.
const MAX_SET: u64 = 64 << 10;
/// Readable for the package installer, unlike Monke's own folder.
const STAGED: &str = "/data/local/tmp/monke-clone.apk";

/// The shared storage as `$D`. Some root shells don't have the link `/sdcard`.
const STORAGE: &str = "D=/sdcard; [ -d $D/Android ] || D=/storage/emulated/0; ";

/// One APK per record: kind, path, bytes, changed, version. `END` proves the list
/// is whole. A name with one of the separators in it could pass for another record.
const SOURCES: &str = r#"for p in $(pm list packages 2>/dev/null | sed 's/^package://' | grep '^com\.roblox\.'); do A=$(pm path $p 2>/dev/null | sed -n 's/^package://p'); f=$(echo "$A" | head -n 1); [ -f "$f" ] || continue; v=$(dumpsys package $p 2>/dev/null | grep versionName= | head -n 1 | cut -d= -f2); [ $(echo "$A" | wc -l) -gt 1 ] && v=split; printf '%s\037%s\037%s\037%s\037%s\036' app "$f" "$(stat -c %s "$f")" "$(stat -c %Y "$f")" "$v"; done; cd $D/ && find . -maxdepth 6 -path ./Android -prune -o -type f -iname '*.apk' -size +20971520c -exec sh -c 'R=$(printf "\036"); U=$(printf "\037"); for f; do case "$f" in *$R*|*$U*) continue;; esac; printf "%s\037%s\037%s\037%s\037\036" file "$0/${f#./}" "$(stat -c %s "$f")" "$(stat -c %Y "$f")"; done' $D {} + 2>/dev/null; echo END"#;

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// "app" is installed, "file" lies in the shared storage.
    pub kind: String,
    pub path: String,
    pub size: u64,
    /// Seconds since 1970.
    pub changed: i64,
    /// Of an app; "split" when it is in several APKs, which can't be cloned.
    pub version: String,
}

impl Source {
    pub fn row(&self) -> String {
        format!("{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}", self.kind, self.path, self.size, self.changed, self.version)
    }
}

/// Newest first.
fn parse_sources(out: &str) -> Result<Vec<Source>, String> {
    let (list, end) = out.rsplit_once('\u{1e}').unwrap_or(("", out));
    if end.trim() != "END" {
        return Err("the APKs on this phone could not be read. Try again.".into());
    }
    let mut all: Vec<Source> = list
        .split('\u{1e}')
        .filter_map(|r| {
            let f: Vec<&str> = r.split('\u{1f}').collect();
            let [kind, path, size, changed, version] = f[..] else { return None };
            // A name that isn't UTF-8 has lost characters, so it leads nowhere.
            let ok = matches!(kind, "app" | "file") && path.starts_with('/') && !path.contains('\u{fffd}');
            ok.then_some(Source {
                kind: kind.into(),
                path: path.into(),
                size: size.trim().parse().ok()?,
                changed: changed.trim().parse().ok()?,
                version: version.trim().into(),
            })
        })
        .collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.changed));
    Ok(all)
}

/// What [`sources`] found last; nothing else is copied.
static FOUND: Mutex<Vec<Source>> = Mutex::new(Vec::new());

/// Every APK a clone can be made from, newest first.
pub fn sources() -> Result<Vec<Source>, String> {
    clean_up();
    let all = parse_sources(&root(&format!("{STORAGE}{SOURCES}"), 120)?)?;
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = all.clone();
    Ok(all)
}

fn usable(found: &[Source], path: &str) -> Option<Result<(), String>> {
    let s = found.iter().find(|s| s.path == path)?;
    Some(if s.version == "split" { Err("this app is installed in several parts and can't be cloned. Use a full APK file.".into()) } else { Ok(()) })
}

/// Copies one of the [`sources`] into the file `to`, which Monke has made.
pub fn fetch(path: &str, to: &str) -> Result<(), String> {
    own_file(to, "")?;
    let known = usable(&FOUND.lock().unwrap_or_else(|e| e.into_inner()), path);
    // Monke may have started again since the list was made.
    let known = if known.is_some() { known } else { usable(&sources()?, path) };
    known.unwrap_or_else(|| Err("this APK is no longer there. Look for APKs again.".into()))?;
    copied(&root(&fetch_script(path, to), COPY_SECS)?)
}

/// Writes into the file that is there, so its owner and label stay.
fn fetch_script(path: &str, to: &str) -> String {
    let (from, to) = (quote(path), quote(to));
    format!(
        r#"F={from}; T={to}; if [ ! -f "$F" ]; then echo GONE; elif [ ! -f "$T" ]; then echo "NO the copy has no place"; else E=$( {{ cat "$F" > "$T"; }} 2>&1 ); if [ "$(stat -c %s "$F")" = "$(stat -c %s "$T")" ]; then echo COPIED; else : > "$T"; echo "NO $E"; fi; fi"#
    )
}

/// Puts a copy at `$D/<to>`, whole or not at all.
fn save_script(from: &str, folder: &str, name: &str) -> String {
    let (from, folder, name) = (quote(from), quote(folder), quote(name));
    format!(
        r#"{STORAGE}F={from}; P="$D/"{folder}; T="$P/"{name}; N="$P/.monke.part"; if [ ! -f "$F" ]; then echo GONE; else E=$( {{ mkdir -p "$P" && cat "$F" > "$N"; }} 2>&1 ); if [ "$(stat -c %s "$F")" = "$(stat -c %s "$N" 2>/dev/null)" ] && mv -f "$N" "$T"; then echo COPIED; else rm -f "$N"; echo "NO $E"; fi; fi"#
    )
}

fn copied(out: &str) -> Result<(), String> {
    let last = out.trim();
    if last == "COPIED" {
        Ok(())
    } else if last == "GONE" {
        Err("the file is no longer there".into())
    } else if no_space(last) {
        Err(FULL.into())
    } else {
        let why = last.strip_prefix("NO").unwrap_or(last).trim();
        Err(format!("the file could not be copied{}", if why.is_empty() { String::new() } else { format!(": {}", short(why)) }))
    }
}

const FULL: &str = "there is not enough free space on the phone";

fn no_space(out: &str) -> bool {
    let o = out.to_ascii_lowercase();
    ["insufficient_storage", "no space", "not enough space", "enospc"].iter().any(|w| o.contains(w))
}

fn short(text: &str) -> String {
    text.chars().take(160).collect()
}

/// `text` as one word of a root command, whatever is in it.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Runs a root command that has parts from outside.
pub(crate) fn root(script: &str, secs: u64) -> Result<String, String> {
    fits(script)?;
    device::run_on_this_device_timeout(script, secs).map_err(plain)
}

/// Some root shells cut a longer command off.
fn fits(script: &str) -> Result<(), String> {
    if script.len() < 4096 && !script.contains('\0') { Ok(()) } else { Err("the name of this file is too long".into()) }
}

fn plain(e: String) -> String {
    if e.contains("timeout") { "the phone took too long. Try again.".into() } else { format!("the root command failed ({})", short(&e)) }
}

/// Only files in Monke's own folder, and there below `inside`.
pub(crate) fn own_file(path: &str, inside: &str) -> Result<(), String> {
    let user = |p: &str| {
        let (n, rest) = p.strip_prefix("/data/user/")?.split_once('/')?;
        n.bytes().all(|b| b.is_ascii_digit()).then(|| rest.to_string())
    };
    let rest = path.strip_prefix("/data/data/").map(String::from).or_else(|| user(path));
    let ok = rest.as_deref().and_then(|r| r.strip_prefix("com.monke.tool/")).and_then(|r| r.strip_prefix(inside)).is_some_and(|r| {
        !r.is_empty() && r.split('/').all(|part| !matches!(part, "" | "." | "..")) && !r.chars().any(char::is_control)
    });
    if ok { Ok(()) } else { Err("this is not a file of Monke".into()) }
}

pub(crate) fn package_name(p: &str) -> bool {
    let part = |s: &str| s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    p.len() <= 200 && p.contains('.') && p.split('.').all(part)
}

/// Whether a clone may be installed as `pkg`: never over an app that isn't one.
fn may_install(pkg: &str, installed: bool, clients: &[String]) -> Result<(), String> {
    if !package_name(pkg) {
        Err("this is not a valid package name".into())
    } else if pkg == "com.monke.tool" || pkg == "com.roblox.client" {
        Err(format!("a clone can't replace {pkg}. Give it another package name."))
    } else if installed && !clients.iter().any(|c| c == pkg) {
        Err(format!("another app on this phone is already called {pkg}. Give the clone another package name."))
    } else {
        Ok(())
    }
}

fn stage_script(apk: &str) -> String {
    let apk = quote(apk);
    // `cp` gives the copy the label of its new folder.
    format!(
        r#"F={apk}; if [ ! -f "$F" ]; then echo GONE; else rm -f {STAGED}; E=$( {{ cp "$F" {STAGED} && chmod 644 {STAGED}; }} 2>&1 ); if [ "$(stat -c %s "$F")" = "$(stat -c %s {STAGED} 2>/dev/null)" ]; then echo COPIED; else rm -f {STAGED}; echo "NO $E"; fi; fi"#
    )
}

fn install_script(pkg: &str) -> String {
    // Without the file this is a second run after a lost answer: leave the client alone.
    format!(
        "[ -f {STAGED} ] || {{ echo REPEATED; exit; }}; {}; {}; o=$(pm install -r {STAGED} 2>&1); rm -f {STAGED}; echo \"$o\"",
        device::kill_script(pkg),
        device::wait_pids_gone_script(&[pkg.to_string()])
    )
}

/// What `pm install` said, as "" or a reason for the user.
fn install_result(out: &str) -> Result<(), String> {
    if out.lines().any(|l| l.trim() == "Success") {
        return Ok(());
    }
    let has = |words: &[&str]| words.iter().any(|w| out.contains(w));
    Err(if has(&["UPDATE_INCOMPATIBLE", "INCONSISTENT_CERTIFICATES", "SHARED_USER_INCOMPATIBLE"]) {
        "the installed app of this name is signed with another key. Uninstall it first, which also removes its login, then install the clone.".into()
    } else if has(&["VERSION_DOWNGRADE"]) {
        "a newer version of this clone is installed. Uninstall it first, which also removes its login, then install this one.".into()
    } else if no_space(out) {
        FULL.into()
    } else if has(&["CONFLICTING_PROVIDER", "DUPLICATE_PERMISSION"]) {
        "it clashes with another app on this phone. Uninstall that one first, or give the clone another package name.".into()
    } else if has(&["NO_MATCHING_ABIS", "CPU_ABI_INCOMPATIBLE"]) {
        "this Roblox version is not made for the processor of this phone".into()
    } else if has(&["OLDER_SDK"]) {
        "this Roblox version needs a newer Android".into()
    } else if has(&["DEPRECATED_SDK"]) {
        "this Android wants apps with a higher target SDK. Change it in the clone's options.".into()
    } else if has(&["MISSING_SPLIT"]) {
        "the APK is only one part of an app. Use a full APK file.".into()
    } else if has(&["VERIFICATION_FAILURE", "VERIFICATION_TIMEOUT"]) {
        "the phone's app check (Play Protect) refused the clone. Switch it off or allow the clone, then try again.".into()
    } else if has(&["USER_RESTRICTED", "INSTALL_FAILED_ABORTED"]) {
        "this phone does not allow the install".into()
    } else if has(&["INVALID_APK", "PARSE_FAILED", "FAILED_DEXOPT"]) {
        "Android can't read this APK. Make the clone again.".into()
    } else {
        let why = out.trim().lines().last().unwrap_or("no answer");
        format!("Android refused the clone: {}", short(why))
    })
}

/// Prints SAME when the phone has exactly this APK as `pkg`.
fn same_script(apk: &str, pkg: &str) -> String {
    format!(r#"I=$(pm path {pkg} 2>/dev/null | head -n 1 | sed 's/^package://'); [ -f "$I" ] && cmp -s "$I" {} && echo SAME; echo END"#, quote(apk))
}

/// Holds the one staged file, so one install at a time.
static ONE: Mutex<()> = Mutex::new(());

/// Removes what an install or a save left behind when Monke was closed meanwhile.
fn clean_up() {
    if let Ok(_free) = ONE.try_lock() {
        let _ = root(&format!("{STORAGE}rm -f {STAGED} \"$D/Download/Monke Clones/.monke.part\"; echo ok"), 30);
    }
}

/// Installs a finished clone from Monke's cache, over an older one of its name.
pub fn install(apk: &str, pkg: &str) -> Result<(), String> {
    own_file(apk, "cache/")?;
    // Checked before the name goes into a root command.
    may_install(pkg, false, &[])?;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    clients::forget();
    let there = device::is_installed(pkg).ok_or("the phone did not say which apps it has. Try again.")?;
    may_install(pkg, there, &clients::found(&Config::load()))?;
    let out = root(&stage_script(apk), COPY_SECS)
        .and_then(|o| copied(&o))
        .and_then(|()| {
            // Only an installed client has to be kept from opening meanwhile.
            let s = install_script(pkg);
            if there { device::run_client_action_timeout(&s, INSTALL_SECS).map_err(plain) } else { root(&s, INSTALL_SECS) }
        });
    if out.is_err() {
        let _ = root(&format!("rm -f {STAGED}; echo ok"), 30);
    }
    clients::forget();
    let res = out.and_then(|o| install_result(&o));
    // The answer can get lost although Android finished: the phone decides.
    if res.is_err() && root(&same_script(apk, pkg), 120).is_ok_and(|o| o.lines().any(|l| l.trim() == "SAME")) {
        return Ok(());
    }
    res
}

fn file_name(name: &str) -> Result<(), String> {
    // 255 bytes with ".apk" is what the storage takes.
    let ok = !name.trim().is_empty() && !name.starts_with('.') && name.len() <= 250 && !name.contains('/') && !name.chars().any(char::is_control);
    if ok { Ok(()) } else { Err("this name can't be used for a file".into()) }
}

/// Copies a finished clone to `Download/Monke Clones/<name>.apk`.
pub fn save(apk: &str, name: &str) -> Result<(), String> {
    save_as(apk, "Download/Monke Clones", &format!("{name}.apk"))
}

/// Copies a file of Monke to the storage everyone sees.
pub(crate) fn save_as(file: &str, folder: &str, name: &str) -> Result<(), String> {
    own_file(file, "")?;
    file_name(name)?;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    copied(&root(&save_script(file, folder, name), COPY_SECS)?)
}

fn read_set_script() -> String {
    format!(
        r#"{STORAGE}F=$D/Download/clones.json; if [ ! -f $F ]; then echo NONE; elif [ "$(stat -c %s $F)" -gt {MAX_SET} ]; then echo BIG; else echo TEXT; cat $F; fi"#
    )
}

fn set_in(out: &str) -> Result<String, String> {
    match out.split_once('\n').map_or((out, ""), |(a, b)| (a, b)) {
        ("TEXT", text) if text.contains(['\u{fffd}', '\0']) => Err("clones.json is not a UTF-8 text file".into()),
        ("TEXT", text) => Ok(text.trim_start_matches('\u{feff}').into()),
        ("NONE", _) => Err("there is no clones.json in the Download folder".into()),
        ("BIG", _) => Err("clones.json is larger than 64 KB, so it is not a list of clones".into()),
        _ => Err("clones.json could not be read".into()),
    }
}

/// The text of `Download/clones.json`.
pub fn read_set() -> Result<String, String> {
    set_in(&root(&read_set_script(), 30)?)
}

/// Copies Monke's `file` to `Download/clones.json`.
pub fn save_set(file: &str) -> Result<(), String> {
    own_file(file, "")?;
    match std::fs::metadata(file) {
        Ok(m) if m.len() > MAX_SET => return Err("the list of clones is larger than 64 KB".into()),
        Ok(_) => {}
        Err(_) => return Err("the file is no longer there".into()),
    }
    copied(&root(&save_script(file, "Download", "clones.json"), 60)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn sh(script: &str) -> String {
        let out = std::process::Command::new("sh").args(["-c", script]).output().unwrap();
        assert!(out.stderr.is_empty(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn text(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    /// A folder with `sdcard/Android` in it, and its path for the scripts.
    fn phone(name: &str) -> (PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("monke-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sdcard/Android/data")).unwrap();
        let root = text(&dir);
        (dir, root)
    }

    fn big(p: &Path, len: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::File::create(p).unwrap().set_len(len).unwrap();
    }

    #[test]
    fn apks_are_found_with_any_name() {
        let (dir, root) = phone("sources");
        let mb = 1 << 20;
        let odd = "Rob'lox $(x) `y` & ü; 2.APK";
        big(&dir.join("sdcard/Download/a b").join(odd), 21 * mb);
        big(&dir.join("sdcard/top.apk"), 22 * mb);
        big(&dir.join("sdcard/small.apk"), 20 * mb);
        big(&dir.join("sdcard/other.zip"), 30 * mb);
        big(&dir.join("sdcard/Android/data/x/hidden.apk"), 30 * mb);
        big(&dir.join("sdcard/1/2/3/4/5/6/deep.apk"), 30 * mb);
        big(&dir.join("app/one/base.apk"), 5);
        big(&dir.join("app/two/base.apk"), 6);
        let fake = format!(
            r#"pm() {{ case "$1 $2" in "list packages") printf 'package:com.roblox.client\npackage:com.roblox.client.vn\npackage:org.com.roblox.x\npackage:free.nokaA\n';; "path com.roblox.client") echo "package:{root}/app/one/base.apk";; "path com.roblox.client.vn") printf 'package:{root}/app/two/base.apk\npackage:{root}/app/two/split_config.apk\n';; *) echo "package:/wrong";; esac; }}; dumpsys() {{ printf '    versionCode=1\n    versionName=2.650.1\n    versionName=1.0\n'; }}; "#
        );
        let out = sh(&format!("{fake}{STORAGE}{SOURCES}").replace("/sdcard", &format!("{root}/sdcard")));
        // On the PC the folder begins with a drive.
        let mut all = parse_sources(&out.replace(&root, "")).unwrap();
        all.sort_by_key(|s| s.size);
        let seen: Vec<_> = all.iter().map(|s| (s.kind.as_str(), s.path.clone(), s.size, s.version.as_str())).collect();
        assert_eq!(
            seen,
            [
                ("app", "/app/one/base.apk".to_string(), 5, "2.650.1"),
                ("app", "/app/two/base.apk".to_string(), 6, "split"),
                ("file", format!("/sdcard/Download/a b/{odd}"), 21 * mb, ""),
                ("file", "/sdcard/top.apk".to_string(), 22 * mb, ""),
            ],
            "{out:?}"
        );
        assert!(all.iter().all(|s| s.changed > 1_700_000_000));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_list_of_apks_is_whole_and_newest_first() {
        let rec = |path: &str, at: u32| format!("file\u{1f}{path}\u{1f}30000000\u{1f}{at}\u{1f}\u{1e}");
        let out = format!("{}{}{}END\n", rec("/sdcard/old.apk", 5), rec("/sdcard/two\nlines.apk", 9), rec("/sdcard/bad\u{fffd}.apk", 7));
        let all = parse_sources(&out).unwrap();
        assert_eq!(all.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), ["/sdcard/two\nlines.apk", "/sdcard/old.apk"]);
        assert_eq!(all[1].row(), "file\u{1f}/sdcard/old.apk\u{1f}30000000\u{1f}5\u{1f}");
        assert_eq!(parse_sources("END\n"), Ok(vec![]));
        for cut in ["", &out[..out.len() - 5], &rec("/a.apk", 1)] {
            assert!(parse_sources(cut).is_err(), "{cut:?}");
        }
        let split = Source { version: "split".into(), ..all[0].clone() };
        assert_eq!(usable(&all, "/sdcard/old.apk"), Some(Ok(())));
        assert!(usable(&all, "/data/system/users.xml").is_none());
        assert!(usable(&[split], "/sdcard/two\nlines.apk").unwrap().is_err());
    }

    #[test]
    fn copies_are_whole_or_not_there() {
        let (dir, root) = phone("copy");
        let from = dir.join("it's $(a) clone.apk");
        std::fs::write(&from, "an apk").unwrap();
        let to = dir.join("mine");
        assert!(copied(&sh(&fetch_script(&text(&from), &text(&to)))).is_err(), "only into a file that is there");
        std::fs::write(&to, "").unwrap();
        assert_eq!(copied(&sh(&fetch_script(&text(&from), &text(&to)))), Ok(()));
        assert_eq!(std::fs::read(&to).unwrap(), b"an apk");
        // The storage is full in the middle.
        let full = "cat() { printf an; echo 'cat: write error: No space left on device' >&2; }; ";
        assert_eq!(copied(&sh(&format!("{full}{}", fetch_script(&text(&from), &text(&to))))).unwrap_err(), FULL);
        assert_eq!(std::fs::metadata(&to).unwrap().len(), 0);
        assert!(copied(&sh(&fetch_script(&format!("{root}/gone"), &text(&to)))).unwrap_err().contains("no longer"));

        let here = |s: String| s.replace("/sdcard", &format!("{root}/sdcard"));
        let save = |pre: &str| copied(&sh(&format!("{pre}{}", here(save_script(&text(&from), "Download/Monke Clones", "Astral [A] 'x'.apk")))));
        let folder = dir.join("sdcard/Download/Monke Clones");
        let names = || std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().to_string()).collect::<Vec<_>>();
        assert_eq!(save(full).unwrap_err(), FULL);
        assert!(names().is_empty(), "{:?}", names());
        assert_eq!((save(""), save("")), (Ok(()), Ok(())), "also over an older one");
        assert_eq!(names(), ["Astral [A] 'x'.apk"]);
        assert_eq!(std::fs::read(folder.join("Astral [A] 'x'.apk")).unwrap(), b"an apk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_list_of_clones_is_read_and_written() {
        let (dir, root) = phone("set");
        let read = || set_in(&sh(&read_set_script().replace("/sdcard", &format!("{root}/sdcard"))));
        assert!(read().unwrap_err().contains("no clones.json"));
        let mine = dir.join("mine.json");
        std::fs::write(&mine, "{\n \"clones\": {\"1\": {\"label\": \"ü 'x'\"}}\n}\n").unwrap();
        let script = save_script(&text(&mine), "Download", "clones.json").replace("/sdcard", &format!("{root}/sdcard"));
        assert_eq!(copied(&sh(&script)), Ok(()));
        assert_eq!(read().unwrap(), std::fs::read_to_string(&mine).unwrap());
        let file = dir.join("sdcard/Download/clones.json");
        std::fs::write(&file, "\u{feff}{}").unwrap();
        assert_eq!(read().unwrap(), "{}");
        std::fs::write(&file, b"\xff\xfe{\0}\0").unwrap();
        assert!(read().unwrap_err().contains("UTF-8"));
        std::fs::write(&file, vec![b' '; MAX_SET as usize]).unwrap();
        assert!(read().is_ok());
        std::fs::write(&file, vec![b' '; MAX_SET as usize + 1]).unwrap();
        assert!(read().unwrap_err().contains("64 KB"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_monkes_own_files_are_touched() {
        for ok in ["/data/user/0/com.monke.tool/cache/a.apk", "/data/data/com.monke.tool/cache/x/it's.apk"] {
            assert_eq!((own_file(ok, "cache/"), own_file(ok, "")), (Ok(()), Ok(())), "{ok}");
        }
        assert!(own_file("/data/data/com.monke.tool/files/a", "").is_ok());
        for bad in [
            "",
            "/data/data/com.monke.tool/files/a",
            "/data/data/com.monke.tool/cache/",
            "/data/data/com.monke.tool/cache/../files/a",
            "/data/data/com.monke.tool.x/cache/a",
            "/data/data/com.other/cache/a",
            "/data/user/../data/com.monke.tool/cache/a",
            "/sdcard/a.apk",
            "/data/data/com.monke.tool/cache/a\nb",
        ] {
            assert!(own_file(bad, "cache/").is_err(), "{bad}");
        }
        for ok in ["Astral A", "Astral [A] v2.650", "it's ü"] {
            assert!(file_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", " ", "..", ".hidden", "a/b", "a\nb", "a\0", &"x".repeat(251)] {
            assert!(file_name(bad).is_err(), "{bad:?}");
        }
        assert!(fits("true").is_ok() && fits(&"x".repeat(4096)).is_err());
    }

    #[test]
    fn a_clone_replaces_only_a_clone() {
        let clients = ["astral.A".to_string(), "com.roblox.client".to_string()];
        assert!(may_install("astral.A", true, &clients).is_ok());
        assert!(may_install("astral.B", false, &clients).is_ok());
        assert!(may_install("com.whatsapp", true, &clients).unwrap_err().contains("another app"));
        for bad in ["com.monke.tool", "com.roblox.client", "", "astral", "astral.", "astral.1", "a.b;reboot", "a.b c", "a.$(x)", "a.b\n", "a.-r"] {
            assert!(may_install(bad, false, &clients).is_err() && may_install(bad, true, &clients).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn root_commands_are_valid_and_short() {
        let long = format!("/data/user/0/com.monke.tool/cache/{}.apk", "x".repeat(200));
        for s in [
            format!("{STORAGE}{SOURCES}"),
            fetch_script(&long, &long),
            save_script(&long, "Download/Monke Clones", &long[40..]),
            stage_script(&long),
            install_script("astral.floatA"),
            same_script(&long, "astral.floatA"),
            read_set_script(),
        ] {
            let out = std::process::Command::new("sh").args(["-n", "-c", &s]).output().unwrap();
            assert!(out.status.success(), "{}\n{s}", String::from_utf8_lossy(&out.stderr));
            assert!(s.len() < 4096, "script too long: {}", s.len());
            assert_eq!(s.matches("force-stop").count(), s.matches("k() {").count(), "one way to close: {s}");
        }
    }

    /// Runs the real scripts with a made-up `pm`.
    #[test]
    fn the_staged_apk_never_stays() {
        let (dir, root) = phone("stage");
        let staged = dir.join("staged.apk");
        let apk = dir.join("clone 'A'.apk");
        std::fs::write(&apk, "an apk").unwrap();
        let here = |s: String| s.replace(STAGED, &format!("{root}/staged.apk"));
        let fake = |answer: &str| format!(r#"am() {{ :; }}; dumpsys() {{ :; }}; pidof() {{ :; }}; pm() {{ [ "$1 $2" = "install -r" ] && [ "$(cat $3)" = "an apk" ] && echo '{answer}'; }}; "#);
        for (answer, word) in [("Success", ""), ("Failure [INSTALL_FAILED_VERSION_DOWNGRADE]", "Uninstall it first")] {
            assert_eq!(copied(&sh(&here(stage_script(&text(&apk))))), Ok(()));
            assert!(staged.exists());
            let out = install_result(&sh(&format!("{}{}", fake(answer), here(install_script("astral.A")))));
            assert!(!staged.exists());
            assert!(out.err().unwrap_or_default().contains(word));
        }
        // A second run after a lost answer finds no file, and the phone is asked instead.
        assert_eq!(sh(&format!("{}{}", fake("Success"), here(install_script("astral.A")))).trim(), "REPEATED");
        for (there, same) in [("an apk", true), ("another", false)] {
            std::fs::write(dir.join("base.apk"), there).unwrap();
            let pm = format!("pm() {{ echo 'package:{root}/base.apk'; }}; ");
            assert_eq!(sh(&format!("{pm}{}", same_script(&text(&apk), "astral.A"))).contains("SAME"), same);
        }
        assert!(!sh(&format!("pm() {{ :; }}; {}", same_script(&text(&apk), "astral.A"))).contains("SAME"));
        let full = "cp() { printf an > $2; echo 'cp: No space left on device' >&2; return 1; }; ";
        assert_eq!(copied(&sh(&format!("{full}{}", here(stage_script(&text(&apk)))))).unwrap_err(), FULL);
        assert!(!staged.exists() && apk.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn androids_answer_becomes_a_reason() {
        assert!(install_result("Success\n").is_ok());
        for (said, word) in [
            ("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Package astral.A signatures do not match]", "Uninstall it first"),
            ("Failure [INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES]", "another key"),
            ("Failure [INSTALL_FAILED_VERSION_DOWNGRADE]", "Uninstall it first"),
            ("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]", "free space"),
            ("Error: java.io.IOException: Requested internal only, but not enough space", "free space"),
            ("Failure [INSTALL_FAILED_CONFLICTING_PROVIDER: x]", "clashes"),
            ("Failure [INSTALL_FAILED_NO_MATCHING_ABIS]", "processor"),
            ("Failure [INSTALL_PARSE_FAILED_NOT_APK]", "Make the clone again"),
            ("Failure [INSTALL_FAILED_SOMETHING]", "INSTALL_FAILED_SOMETHING"),
            ("", "no answer"),
        ] {
            assert!(install_result(said).unwrap_err().contains(word), "{said}");
        }
    }
}
