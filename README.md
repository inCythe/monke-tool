# Monke Tool

Roblox auto-rejoin app for Android. Monitors the Roblox clients on a phone and
re-launches / rejoins accounts when they crash, disconnect or lose their
executor, using a native Rust engine and a Kotlin/Compose UI.

> **Android 10+ (arm64-v8a) · root required.** Works with official
> `com.roblox.client` packages and renamed clones (e.g. `free.nokaA`,
> `free.nokaB`).

---

## Features

Client Cloner returns in 0.15.3 with an optional native headless prototype for
supported ARM64 engines. Choose an original APK, configure clones, and save or
install them. Existing saved clone settings remain available. Remove All clears
the clone definitions; it does not uninstall clients or erase their data.

- **Per-client CPU/RAM** — batched process CPU time and RSS every two seconds
  while Monke is visible. Percentage bars match the header: CPU is the client's
  share of total logical CPU capacity; RAM is its RSS share of device memory.
  RSS includes shared pages and is not unique memory/PSS. A small authenticated
  native root broker handles phones that deny the display helper access to client
  processes, without starting a shell for every sample. Unavailable metrics include
  a diagnostic reason rather than being reported as zero.
  A CPU breakdown separates client work, Monke, the display helper and residual
  system/other time. Reported VM steal time is shown as host contention separately
  from Android work; measurements use different short windows and are approximate.
- **Live preview navigation** — Back goes to a visible live client. Android
  Home and Recents act on Monke normally. Recents miniature bounds cannot become
  the preview's permanent crop. A fixed-size SurfaceView keeps capture buffers
  independent of the resumed UI layout; explicit preview attachment restores the
  client's fullscreen task bounds without changing task focus. Foreground gating hides unrelated apps behind a
  placeholder; this is best-effort display capture, not private task-layer capture.
- **Optional native headless** — enable Native headless in the clone's options,
  then turn on **Settings → Performance → Native headless**. Compatible running
  clients default to Compatibility startup: a fresh in-game monitor verdict,
  30 seconds of warm-up and 120 normal prepare calls. Both warm-up thresholds are
  configurable; Immediate mode can start without the in-game delay or monitoring.
  The first complete prepare/draw pair still initializes each render view.
  Opening requests normal drawing. A green
  **Headless active** indicator requires fresh increases in both native skip
  counters; missing/unsupported adapters and stale status are labelled. Card
  capture pauses and shows a placeholder during reduction, clearing retained
  frames. See [adapter source and limits](native-headless/README.md).
  This preserves original packaged engine/DEX/assets and still requires phone
  checks for farming progress, rendering restoration and resource savings.
- **Per-client cookie login** — choose Cookie login on a client and enter your
  session in the themed, masked dialog. Monke saves it through the selected
  client's Android CookieManager and lets Roblox authenticate after opening.
  The previous account identity is cleared; Roblox supplies the real identity.
  Compatible test-signed clones can receive or upgrade the
  login provider automatically while retaining app data; differently signed
  originals must be cloned first. See [provider details](client-login/README.md).
- **Optional RAM trimming** — Settings → Performance offers Gentle, Balanced,
  Strong and a custom MB target per client. Kernel reclaim is bounded and the
  target is best effort. Smart pause stops work for low/unknown FPS, busy storage,
  or low available memory and can be disabled. Kernel support varies; status shows
  submitted requests and observed RSS changes. ZRAM/KSM controls are not included.
  See [reclaim implementation and limits](native-stats/README.md).
- **Lighter defaults** — 640 × 360 client displays, 240-pixel card pictures,
  and card buttons on the right. Old standard display/picture defaults migrate
  once; other selected sizes remain. Settings remembers its last section.
- **Card controls** — minimum height follows the real action count, including
  seven side buttons and extra bottom rows. Loading indicators use a small
  frame-clock arc that moves independently of Android's animation-duration scale.

- **Auto-rejoin** — per-client state from the Roblox client's own logcat
  output (in game / teleporting / disconnected / banned / dead), close →
  deep-link launch. No presence API needed.
- **Executor check** — a Lua heartbeat runs inside the executor; a missing or
  silent heartbeat marks the account *Not loaded* and restarts the client after
  `exec_wait_s` (debounced, so a single missed poll does not flip the state).
- **Multi-account** — every logged-in client on the phone is detected
  automatically (account `Username` / `UserId` from `appStorage.json`).
- **Clients inside Monke** — every client runs on a screen of its own (a virtual
  display) and shows up as a card with its picture. Tap one to play in it.
- **Background service** — keeps monitoring alive
  (deviceidle whitelist + partial wake lock, no notification). If Android kills
  the process, monitoring resumes on its own and keeps the clients that are
  still in a game. Start, a reboot and an APK update close every client and
  launch it again; Stop closes them all.
- **Any version, any time** — Settings → Update lists every published version;
  each has its own GitHub release, and older ones can be installed again.
- **No accessibility hacks** — a 1x1 transparent overlay only forces landscape.
- **Discord webhooks** (optional) and per-account place overrides.

## Repository layout

```
├── android/            Kotlin + Jetpack Compose app (Gradle project)
│   └── app/src/main/   MainActivity, MonkeService, BootReceiver, Native (JNI)
├── engine/             Rust engine + desktop eframe UI (cargo package)
│   ├── src/            state machine, device control, JNI bridge, icons
│   ├── android-res/    launcher icons used by cargo-apk
│   └── icons/          Lucide SVG sources
├── native-headless/    Optional Rust visual-job adapter, provider, builder/tests
├── examples/           sanitized example monke-config.json

├── README.md
└── LICENSE (MIT)
```

## How it works

```
┌────────────────────────── Android app (Kotlin/Compose) ─────────────────────────┐
│ MainActivity  ──  Native (JNI)  ──  MonkeService (background service)           │
└───────────────────────────────────┬─────────────────────────────────────────────┘
                                    │ JNI: startEngine / status / accounts / logs
┌───────────────────────────────────┴─────────────────────────────────────────────┐
│                         Rust engine (libmonke_app.so)                           │
│  engine loop ── device::probe_script()   → per-client logcat state             │
│              ── device::read_heartbeats() → executor loaded / missing          │
│              ── safe launch/kill scripts (root shell: su / vu / sh)            │
│              ── config: /data/data/com.monke.tool/files/monke-config.json      │
└─────────────────────────────────────────────────────────────────────────────────┘
```

- **State detection** is log-only: each client's
  `logcat -s Roblox --pid=<pid>` output supplies join lines, place ids,
  ready/teleport/disconnect markers. The engine keeps a single writer for
  every resolved state (`Online` / `Teleporting` / `Backgrounded` /
  `Restarting` / `Disconnected` / `Offline`) with monotonic timers.
- **Screens**: `ScreenHelper` is a small process started from the root shell. It
  owns one virtual display per client, so clients keep running while Android
  restarts Monke. Launching is a VIEW deep link to
  `<pkg>/com.roblox.client.ActivityProtocolLaunch` with `--display <n>`.
- **Executor heartbeat**: `engine::HEARTBEAT_LUA` is installed into every
  autoexec folder and writes `monke_exec_<user>.json` every 0.5 s once the game
  is loaded and `LocalPlayer` exists.

## Build

### Requirements

- Rust (stable, or the toolchain pinned in `engine/rust-toolchain.toml`)
- Android SDK (platform 34, build-tools 35) + NDK `27.2.12479018`
- JDK 17+ and Gradle 8.x
- `cargo-apk` (`cargo install cargo-apk`)

### 1. Build the Rust engine (Android `.so`)

```bash
cd engine
export ANDROID_HOME=/path/to/Android/Sdk
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018
cargo apk build --release --lib
```

Copy the native library out of the cargo-apk output into the Gradle project:

```bash
mkdir -p ../android/app/src/main/jniLibs/arm64-v8a
unzip -o -j target/release/apk/monke-app.apk lib/arm64-v8a/libmonke_app.so \
  -d ../android/app/src/main/jniLibs/arm64-v8a/
```

(Plain `cargo build` cannot configure the NDK for `aws-lc-sys`; `cargo apk`
does. Check the `.so` is fresh with `strings <so> | grep "settings saved"`.)

### 2. Build the APK (Gradle)

```bash
cd ../android
export ANDROID_HOME=/path/to/Android/Sdk
export JAVA_HOME=/path/to/jdk
gradle --no-daemon assembleDebug
# → app/build/outputs/apk/debug/app-debug.apk
```

### Desktop engine (optional)

The same Rust crate also builds a desktop eframe window:

```bash
cd engine && cargo run --release
```

## Install

Download the latest `monke-app.apk` from
[Releases](../../releases/latest) and sideload it (`adb install` or
`vs file push <pad> --url <url> --install --package com.monke.tool`).

Post-install on a phone:

```bash
cmd appops set com.monke.tool SYSTEM_ALERT_WINDOW allow
```

Then open Monke and press **Start monitoring** (or reboot: the boot receiver
starts monitoring).

## Configuration

Saved on the phone at
`/data/data/com.monke.tool/files/monke-config.json` (see
[`examples/monke-config.example.json`](examples/monke-config.example.json)):

| Key | Meaning |
| --- | --- |
| `accounts[]` | `username`, `user_id`, `package`, optional `server` / `pad_code` |
| `default_server` | place id used when an account has no override |
| `exec_check` | enable the executor heartbeat check |
| `exec_wait_s` | seconds to wait for the heartbeat after joining |
| `launch_timeout` | max seconds to wait for a client launch |
| `poll_secs` | state poll interval |
| `client_height` | height in pixels of each client's screen, 240 to 1080 |
| `kill_all_before_launch` | stop every client before the queue starts |
| `kill_all_after_min` | scheduled full restart period (0 = off) |
| `webhook_url` | optional Discord webhook |

## Tests

```bash
cd engine && cargo test --lib
```

Unit tests cover the state resolver, client scripts (run with stand-in commands),
teleport/disconnect handling, icon rendering and executor-heartbeat debouncing.

## Notes

- Resource diagnosis and optimization details: [PERFORMANCE.md](PERFORMANCE.md).
  The Android app uses Kotlin/Compose with a Rust engine; the optional egui
  window is a separate entry point. Virtual displays, Roblox rendering and
  thumbnail copies contribute resource costs independently of UI language.

- Root is required (`su`, or a vendor wrapper such as `/system/bin/vu` on cloud
  phones). Without root the app shows a blocking warning and Start refuses.
- Cloud phones that expose `/system/bin/vu` work the same way as Magisk `su`.
- Logs: `logcat -d | grep monke_app`.

## License

MIT — see [`LICENSE`](LICENSE).
