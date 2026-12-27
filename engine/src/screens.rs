//! Every client runs on a screen of its own inside Monke instead of floating
//! on the phone's screen. `Screens.kt` gets those screens from a helper process
//! (`ScreenHelper.kt`) and says here which client has which one.
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientScreen {
    pub number: i32,
    pub w: i32,
    pub h: i32,
}

static SCREENS: Mutex<Option<HashMap<String, ClientScreen>>> = Mutex::new(None);
/// The helper is up or on its way, so a client without a screen gets one soon.
static EXPECTED: AtomicBool = AtomicBool::new(false);

/// "package=number:WxH,…" is every screen there is; "" = the helper is being
/// started; "off" = there are none, clients open on the phone's own screen.
pub fn set(spec: &str) {
    EXPECTED.store(spec != "off", Ordering::SeqCst);
    let map = spec
        .split(',')
        .filter_map(|e| e.split_once('='))
        .filter_map(|(p, v)| {
            let (n, size) = v.split_once(':')?;
            let (w, h) = size.split_once('x')?;
            let s = ClientScreen { number: n.parse().ok()?, w: w.parse().ok()?, h: h.parse().ok()? };
            (s.number > 0 && s.w > 0 && s.h > 0).then(|| (p.to_string(), s))
        })
        .collect();
    *SCREENS.lock().unwrap_or_else(|e| e.into_inner()) = Some(map);
}

pub fn of(package: &str) -> Option<ClientScreen> {
    SCREENS.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(package.trim()).copied()
}

/// For `am start`: where this client opens.
pub fn flag(package: &str) -> String {
    of(package).map_or_else(String::new, |s| format!("--display {} ", s.number))
}

/// Give a helper that is being restarted time to make the screen, so the
/// client does not open on the phone's own one meanwhile.
pub fn wait_for(package: &str, stop: &AtomicBool) {
    let from = Instant::now();
    while EXPECTED.load(Ordering::SeqCst)
        && of(package).is_none()
        && from.elapsed() < Duration::from_secs(30)
        && !stop.load(Ordering::Relaxed)
    {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Width, height and density of a client's screen. Everything in the client
/// keeps its proportions whatever the height is.
pub fn size(height: u32) -> (i32, i32, i32) {
    let h = height.clamp(240, 1080) as i32 / 2 * 2;
    (h * 16 / 9 / 2 * 2, h, h * 213 / 720)
}

/// Size and density of the phone's own screen, upright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhoneScreen {
    pub w: i32,
    pub h: i32,
    pub dpi: i32,
}

impl PhoneScreen {
    /// From `wm size` and `wm density`; an override wins over the real panel.
    pub fn parse(text: &str) -> Option<Self> {
        let last = |name: &str| text.lines().filter(|l| l.contains(name)).next_back()?.split(':').nth(1).map(str::trim);
        let (w, h) = last("size")?.split_once('x')?;
        let (w, h): (i32, i32) = (w.parse().ok()?, h.parse().ok()?);
        let dpi: i32 = last("density")?.parse().ok()?;
        (w >= 320 && h >= 320 && dpi >= 60).then_some(PhoneScreen { w, h, dpi })
    }
}

/// Where the helper leaves its last words.
const LOG: &str = "/data/local/tmp/monke_screens.log";

/// Starts the helper, in place of one that no longer answers; it reports back
/// to Monke by itself.
pub fn helper_script(apk: &str, secret: &str, uid: i32, build: i32) -> Result<String, String> {
    if apk.contains('\'') || secret.is_empty() || !secret.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("bad helper arguments".into());
    }
    Ok(format!(
        "for p in $(pidof monke_screens); do kill -9 $p; done; (CLASSPATH='{apk}' setsid app_process /system/bin --nice-name=monke_screens com.monke.tool.ScreenHelper root {secret} {uid} {build} </dev/null >{LOG} 2>&1 &); true"
    ))
}

pub fn last_words_script() -> String {
    format!("tail -n 3 {LOG} 2>/dev/null | tr '\\n' ' ' | head -c 300")
}

/// Tests that set the screens take turns.
#[cfg(test)]
pub static TESTS: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_opens_on_its_own_screen_if_it_has_one() {
        let _turn = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        set("free.nokaA=12:1280x720,free.nokaB=13:960x540,free.nokaC=x,free.nokaD=0:1x1");
        let of = |p: &str| super::of(p).map(|s| s.number);
        assert_eq!((of("free.nokaA"), of("free.nokaB"), of("free.nokaC"), of("free.nokaD")), (Some(12), Some(13), None, None));
        assert_eq!((flag("free.nokaB").as_str(), flag("free.nokaZ").as_str()), ("--display 13 ", ""));
        // The helper went away and comes back with another number.
        set("");
        let later = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
            set("free.nokaA=20:1280x720");
        });
        wait_for("free.nokaA", &AtomicBool::new(false));
        assert_eq!(of("free.nokaA"), Some(20));
        later.join().unwrap();
        // No helper on this phone, or monitoring was stopped: no waiting.
        let from = Instant::now();
        wait_for("free.nokaB", &AtomicBool::new(true));
        set("off");
        wait_for("free.nokaA", &AtomicBool::new(false));
        assert!(from.elapsed() < Duration::from_secs(5) && of("free.nokaA").is_none());
    }

    #[test]
    fn the_phones_screen_uses_the_override() {
        let text = "Physical size: 1080x1920\nOverride size: 900x1600\nPhysical density: 320\nOverride density: 267\n";
        assert_eq!(PhoneScreen::parse(text), Some(PhoneScreen { w: 900, h: 1600, dpi: 267 }));
        assert_eq!(PhoneScreen::parse("Physical size: 720x1280\nPhysical density: 240").unwrap().w, 720);
        assert_eq!(PhoneScreen::parse(""), None);
    }

    #[test]
    fn screens_keep_their_shape() {
        assert_eq!(size(720), (1280, 720, 213));
        assert_eq!(size(540), (960, 540, 159));
        assert_eq!(size(360), (640, 360, 106));
        assert_eq!(size(0).1, 240);
    }

    #[test]
    fn the_helper_script_parses_and_takes_no_tricks() {
        for s in [helper_script("/data/app/x==/base.apk", "ab12", 10123, 38).unwrap(), last_words_script()] {
            let out = std::process::Command::new("sh").args(["-n", "-c", &s]).output().unwrap();
            assert!(out.status.success(), "{}\n{s}", String::from_utf8_lossy(&out.stderr));
        }
        assert!(helper_script("/x'; reboot; '", "ab12", 1, 1).is_err());
        assert!(helper_script("/x", "a b", 1, 1).is_err());
    }
}
