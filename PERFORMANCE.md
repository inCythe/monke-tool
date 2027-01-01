# Resource diagnosis — 2027-01-01

This is a source review with host tests and Android compilation checks. There
was no ADB-connected phone during the review. CPU percentages, RAM savings,
GPU load and UI frame times have not been measured on a phone.

## Where the work happens

The installed Android app uses Kotlin/Compose for its activity, Android service,
Binder display helper and UI, and Rust for monitoring and client actions. The
Rust/egui window in `engine/src/lib.rs` is a separate entry point; the Compose
activity does not run that window alongside itself.

| Source | Cost and evidence | Confidence |
| --- | --- | --- |
| Roblox clients on virtual displays | `ScreenHelper.Spare` gives each display an RGBA ImageReader surface and drains arriving frames even when Monke is hidden. Keeping a surface attached keeps the games running. | Confirmed behavior; share of total resource use unmeasured. |
| Display resolution and game FPS | `Config::default` uses client height 720 and FPS cap 0. A 1280 × 720 RGBA buffer alone is about 3.52 MiB before stride, clone title bars and additional buffers; each client also has its own game memory. | Confirmed defaults; actual buffer allocation and game load require device measurements. |
| Thumbnail capture | Each request samples pixels into RGB565 in the helper, transfers a byte array over Binder and copies it into an alternating bitmap. Live previews request up to ten rounds per second, subject to a duty limit. | Confirmed CPU work and allocations; timing unmeasured. |
| Monitor probes | The log stream only wakes the monitor; each monitoring round still starts root shells, reads per-client logcat and inspects processes/activity state. `dumpsys activity` is cached for two seconds. | Confirmed architecture. |
| Log notifications | Previously one unbounded queued message per parsed marker. A burst could retain stale wake-ups and keep triggering extra probe rounds after the burst ended. | Confirmed defect, fixed. |
| Log stream lifetime | Previously the blocking reader checked Stop only after another line arrived, and did not reap the child after killing it. | Confirmed defect, improved. |
| Activity log polling | Previously transferred and parsed up to 500 Activity entries every foreground second, including pages that did not display them. | Confirmed unnecessary work, fixed. |
| Rust/egui redraws | Previously requested an immediate repaint whenever monitoring ran. This could continuously redraw the desktop window. | Confirmed scheduling defect, fixed on desktop. It does not explain Compose app lag. |

The background account-sync worker checks its timer every 250 ms, but the JNI
implementation limits the actual account scan to once per ten seconds. The
timer check is not a four-per-second account scan. The decorative Compose
background is also already cached by size and theme, rather than regenerated
for every frame.

## Changes made

- Bound the log wake-up channel to one message and use nonblocking sends. All
  actual state events still come from the existing cursor-based log probes;
  coalescing notifications does not discard those events.
- Start the notification stream at the newest log line instead of replaying
  the existing log buffer. Full/cursor-based probes still recover client state.
- Separate ownership of the logcat child from the blocking reader so Stop can
  kill and reap the child without waiting for a new log line. The supervisor
  checks every 200 ms. Vendor root wrappers that leave descendants holding the
  stdout pipe still need phone verification; shutdown does not join that pipe
  reader indefinitely.
- Read Activity logs for the visible Activity page only. Export reads a fresh
  copy directly, so exporting from Clients does not export a stale UI snapshot.
- Schedule desktop egui redraws every 250 ms rather than continuously while
  monitoring. State changes still request a repaint. The existing Android
  NativeActivity repaint workaround remains in place.

Two regression tests cover a 100,000-marker burst with an absent consumer,
subsequent notifications, and terminating a silent child without another line.
These are correctness checks, not CPU or RAM benchmarks.

## Rust versus Kotlin

Keep the current split while profiling: Rust owns monitoring and client state;
Kotlin owns Android lifecycle, permissions, surfaces, Binder and the UI. A full
Rust UI is technically possible using the existing egui/NativeActivity entry,
but replacing Compose would not eliminate Roblox rendering, virtual-display
buffers, shell probes or pixel copies. The service, display and helper behavior
would also need to be ported and verified. The existing Rust window demonstrates
that native code can still waste resources through redraw scheduling.

After measuring, the next architectural candidates are sharing one incremental
log reader between notification and state detection, batching root-shell work,
and reducing thumbnail work for offscreen cards. Each needs explicit handling
of dropped logs, truncated output, restarts and stale client processes.

Android guidance supports minimizing the frequency and size of JNI transfers:
[JNI tips](https://developer.android.com/ndk/guides/jni-tips). Native-only
activities are possible, but Android framework display/UI services can still be
useful: [NDK concepts](https://developer.android.com/ndk/guides/concepts).

## Practical tuning and remaining verification

Use the existing settings to try 540p or 360p client height, non-live previews,
a slower thumbnail interval and 240-pixel card pictures. A 360p 16:9 game area
has one quarter of the pixels of 720p; total app memory will not fall by that
ratio. A game FPS cap can help when the executor applies it; verify the reported
`fps`/`capped` heartbeat rather than assuming the external Roblox flags work.
No user settings or defaults were changed in this patch.

Measure Monke, `monke_screens`, the Roblox processes and graphics/system load
separately. Use the same clients, game, resolution, FPS, temperature and warm-up
period. Check Monke hidden, the Clients page, Activity and an opened client.
Record CPU, PSS/native/graphics memory, frame timing and detection/rejoin latency;
also exercise repeated monitoring Start/Stop and check for leftover logcat
processes. Whole-phone CPU alone cannot identify whether Monke or Roblox caused
the load. Prefer a release build with optimization enabled for representative
Compose measurements, following [Android's performance guidance](https://developer.android.com/develop/ui/compose/performance).
