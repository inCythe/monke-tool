//! Monke installs any published version of itself. Every version is a GitHub
//! release of its own; `versions.json` in the newest one lists them all. The
//! APK is checked against its hash and installed as root. Android refuses an
//! APK that is not signed with the installed app's key.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

/// Where releases are published (`CloudPhone/scripts/release_app.py`).
const RELEASES: &str = "https://github.com/inCythe/monke-tool/releases";
const APK: &str = "monke-app.apk";
/// Far above a real APK (about 25 MB); stops an endless answer.
const MAX_APK: u64 = 200 << 20;
/// `cp` gives the copy a label the package installer may read; the app's own
/// folder has not.
const STAGED: &str = "/data/local/tmp/monke-update.apk";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub code: u32,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub notes: String,
}

static BUSY: AtomicBool = AtomicBool::new(false);
/// Percent downloaded; 100 while installing.
static PROGRESS: AtomicU32 = AtomicU32::new(0);

pub fn progress() -> u32 {
    PROGRESS.load(Ordering::Relaxed)
}

/// Newest first, without entries that can't be right.
fn parse(text: &str) -> Result<Vec<Release>, String> {
    let all: Vec<Release> = serde_json::from_str(text).map_err(|_| "the list of versions can't be read")?;
    let ok = |r: &Release| {
        // The name becomes part of a link.
        let name_ok = !r.name.is_empty() && r.name.len() < 20 && r.name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        let hash_ok = r.sha256.len() == 64 && r.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        r.code > 0 && r.size > 0 && r.size <= MAX_APK && name_ok && hash_ok
    };
    let mut all: Vec<Release> = all.into_iter().filter(ok).collect();
    if all.is_empty() {
        return Err("the list of versions can't be read".into());
    }
    all.sort_by_key(|r| std::cmp::Reverse(r.code));
    Ok(all)
}

fn list(base: &str) -> Result<Vec<Release>, String> {
    let text = crate::apis::agent()
        .get(format!("{base}/latest/download/versions.json"))
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("can't reach GitHub ({e})"))?;
    parse(&text)
}

/// Every published version, newest first.
pub fn versions() -> Result<Vec<Release>, String> {
    list(RELEASES)
}

fn download(base: &str, r: &Release, to: &Path) -> Result<(), String> {
    let mut resp = crate::apis::agent()
        .get(format!("{base}/download/v{}/{APK}", r.name))
        .config()
        .timeout_global(Some(Duration::from_secs(900)))
        .build()
        .call()
        .map_err(|e| format!("the download failed ({e})"))?;
    let mut body = resp.body_mut().as_reader();
    let mut file = std::fs::File::create(to).map_err(|e| format!("can't save the update ({e})"))?;
    let (mut hash, mut done, mut buf) = (Sha256::new(), 0u64, vec![0u8; 64 << 10]);
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("the download failed ({e})"))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > r.size {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| format!("can't save the update ({e})"))?;
        PROGRESS.store((done * 100 / r.size) as u32, Ordering::Relaxed);
    }
    file.sync_all().map_err(|e| format!("can't save the update ({e})"))?;
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if done != r.size || !got.eq_ignore_ascii_case(&r.sha256) {
        return Err("the download is damaged or not finished publishing. Try again in a minute.".into());
    }
    Ok(())
}

/// Android closes Monke in the middle of the install. `BootReceiver` opens it
/// again; the detached part is for phones that do not send that signal. `-d`
/// lets an older version replace a newer one; the settings stay.
fn install_script(apk: &str, code: u32) -> String {
    format!(
        r#"cp '{apk}' {STAGED} && chmod 644 {STAGED} || {{ echo "Failure [no space for the update]"; exit 0; }}; rm -f '{apk}'
(setsid sh -c 'i=0; while [ $i -lt 60 ] && [ -f {STAGED} ]; do sleep 2; i=$((i+1)); if dumpsys package com.monke.tool | grep -q "versionCode={code} "; then sleep 15; rm -f {STAGED}; [ -n "$(pidof com.monke.tool)" ] || am start -n com.monke.tool/.MainActivity; break; fi; done' >/dev/null 2>&1 &)
o=$(pm install -r -d {STAGED} 2>&1); case "$o" in *Success*) ;; *) rm -f {STAGED};; esac; echo "$o""#
    )
}

/// What `pm install` said, as "" or a reason for the user.
fn install_result(out: &str) -> Result<(), String> {
    if out.lines().any(|l| l.trim() == "Success") {
        return Ok(());
    }
    Err(if out.contains("UPDATE_INCOMPATIBLE") {
        "this Monke was signed with another key, so it can't update itself. Remove it and install it from the link.".into()
    } else if out.contains("INSUFFICIENT_STORAGE") || out.contains("no space") {
        "there is not enough free space on the phone".into()
    } else if out.contains("VERSION_DOWNGRADE") {
        "this phone does not let an older version replace a newer one. Remove Monke and install the old version from its GitHub page.".into()
    } else {
        let why = out.trim().lines().last().unwrap_or("no answer");
        format!("Android refused the update: {}", why.chars().take(160).collect::<String>())
    })
}

struct Busy;
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// Download, check and install the version with this code. On success Android
/// ends this process, so the caller usually sees no answer.
pub fn install(code: u32, dir: &Path) -> Result<(), String> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("an update is already running".into());
    }
    let _busy = Busy;
    PROGRESS.store(0, Ordering::Relaxed);
    let r = versions()?.into_iter().find(|r| r.code == code).ok_or("this version is no longer published")?;
    let apk: PathBuf = dir.join("update.apk");
    let older = r.code < crate::engine::SEALS_SINCE;
    let out = download(RELEASES, &r, &apk).and_then(|()| {
        PROGRESS.store(100, Ordering::Relaxed);
        if older {
            crate::engine::save_for_older(true)?;
        }
        crate::device::run_on_this_device_timeout(&install_script(&apk.to_string_lossy(), r.code), 300)
    });
    let _ = std::fs::remove_file(&apk);
    let done = out.and_then(|o| install_result(&o));
    if older && done.is_err() {
        let _ = crate::engine::save_for_older(false);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn release(body: &[u8]) -> Release {
        let sha256 = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        Release { code: 15, name: "0.6.2".into(), size: body.len() as u64, sha256, notes: String::new() }
    }

    /// Serves the list and the APK to a few requests.
    fn serve(json: String, apk: Vec<u8>, requests: usize) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming().take(requests) {
                let mut s = s.unwrap();
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let body = if head.starts_with(b"GET /latest/download/versions.json ") {
                    json.as_bytes()
                } else if head.starts_with(b"GET /download/v0.6.2/monke-app.apk ") {
                    &apk[..]
                } else {
                    b"wrong address"
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(body);
            }
        });
        base
    }

    #[test]
    fn a_release_is_read_downloaded_and_checked() {
        let apk = vec![7u8; 300_000];
        let r = release(&apk);
        let base = serve(serde_json::to_string(&[&r]).unwrap(), apk.clone(), 2);
        assert_eq!(list(&base).unwrap(), [r.clone()]);
        let to = std::env::temp_dir().join(format!("monke-up-{}", std::process::id()));
        download(&base, &r, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), apk);
        // Another file, one cut short and one too long are all refused.
        for bad in [vec![8u8; 300_000], vec![7u8; 299_000], vec![7u8; 400_000]] {
            let base = serve(String::new(), bad, 1);
            assert!(download(&base, &r, &to).unwrap_err().contains("damaged"));
        }
        let _ = std::fs::remove_file(to);
    }

    /// Needs the internet: `cargo test --lib published -- --ignored`.
    #[test]
    #[ignore]
    fn the_published_release_downloads() {
        let all = versions().unwrap();
        let r = all[0].clone();
        let to = std::env::temp_dir().join(format!("monke-pub-{}", std::process::id()));
        download(RELEASES, &r, &to).unwrap();
        let _ = std::fs::remove_file(to);
        println!("published: {:?}", all.iter().map(|r| (&r.name, r.code)).collect::<Vec<_>>());
    }

    #[test]
    fn broken_update_information_is_refused() {
        let good = serde_json::to_string(&[release(b"x")]).unwrap();
        assert!(parse(&good).is_ok());
        for bad in ["", "Not Found", "{}", "[]", &good.replace("0.6.2", "../../x"), &good.replace("\"size\":1", "\"size\":0"), &good.replace("\"code\":15", "\"code\":0")] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let mut r = release(b"x");
        r.sha256 = "'; reboot".into();
        let newer = Release { code: 38, name: "0.7.0".into(), ..release(b"y") };
        let all = parse(&serde_json::to_string(&[release(b"x"), r, newer]).unwrap()).unwrap();
        assert_eq!(all.iter().map(|r| r.code).collect::<Vec<_>>(), [38, 15], "newest first, the broken one left out");
    }

    #[test]
    fn androids_answer_becomes_a_reason() {
        assert!(install_result("Success\n").is_ok());
        assert!(install_result("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: x]").unwrap_err().contains("another key"));
        assert!(install_result("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]").unwrap_err().contains("free space"));
        assert!(install_result("Failure [INSTALL_FAILED_VERSION_DOWNGRADE]").unwrap_err().contains("older version"));
        assert!(install_result("").unwrap_err().contains("no answer"));
    }
}
