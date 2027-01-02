# Optional native visual adapter

This is a render-disabled prototype, not a full null graphics backend. It skips
paired RenderView prepare/draw methods in supported ARM64 engines while leaving
the outer job/handoff and traced script dispatcher call sites intact. GPU and
render resources remain allocated; visual-state-dependent scripts can behave
differently. Farming throughput still requires phone testing.

`profiles.tsv` is the audited engine SHA-256/build-ID/vtable/method allowlist.
The cloner streams the original engine hash before adding this adapter. At runtime
the adapter checks the build ID, RELRO range and original method pointers. An
unknown engine or pairing fault leaves normal drawing enabled. Original engine
instruction bytes, DEX and packaged assets are preserved in the APK.

Monke renews a six-second background lease every two seconds. Opening a client
requests normal drawing; loss of Monke control expires the lease. A complete first
pair initializes each render view. The native library itself has no timed gate;
the controller's default Compatibility policy supplies configurable warm-up.
Skipped pairs are paced at no more than about 15 per second to replace lost GPU
backpressure. This affects render-thread timing and is not an independent
simulation scheduler. Restoration occurs at a subsequent complete pair.

Monke 0.15.6 discovers running clients on its virtual displays independently of
whether the rejoin monitor is enabled. Compatibility mode is the default,
restoring the user-confirmed working prototype's delayed activation: require a
fresh in-game monitor verdict, then warm up normally for 30 seconds and at least
120 normal prepare calls. Settings exposes both thresholds (0–300 seconds,
0–10000 calls); both must finish. Only normal calls after this warm-up begins
count, excluding historical skipped work. Opening the live client, leaving the
in-game state or restarting the process resets the compatibility warm-up.
Immediate mode retains startup activation using the first-pair guard and can
operate without monitoring. This is a configurable policy change, not proof
that early activation caused a reported phone regression.

The existing system helper supplies live
PID inventory; its native stats broker is a read-only fallback. Monitoring's fresh
targets are a fallback only when no live inventory is available. Missing adapters
are labelled, not silently omitted. Existing handles request normal drawing on
opening a live client, without launching closed clients or changing task focus.

The green **Headless active** indicator requires fresh increases in both prepare
and draw skip counters for the same PID, in a sample window no longer than six
seconds, while the adapter reports attached/reduced and no error. Historical
totals, a PID restart, initialization and stalled samples cannot confirm it. The
adapter sample clock is relative to library load, not Android uptime; RPC duration
and Monke's receipt time bound freshness. An unrefreshed green state expires.

During requested reduction Monke stops the helper's thumbnail sampling and clears
retained card images, displaying **Card preview paused**. The placeholder is not
proof that native skipping works; the counter indicator supplies that evidence.
Opening a live view restores normal drawing and card capture policy. This does
not turn the prototype into a full null graphics device or verify farming.

The provider accepts Monke's pinned signing certificate, the same UID and root.
It exposes bounded mode/status calls, not a script or command executor. Do not
remove its caller checks. Home and Recents are not routed through this adapter.

Run `python native-headless/build_assets.py --monke-apk <controller.apk>` from the
repository root to build the packaged assets. The controller APK is only used to
verify/extract its public signer fingerprint. Android SDK/NDK, JDK and Rust tools
are required. The native source is mirrored from the adjacent AppCloner project;
keep `native/`, `profiles.tsv` and provider source synchronized when changing it.
No proprietary APK or engine is included here.

Checks: `cargo test --manifest-path native-headless/native/Cargo.toml --offline`
and `python -m unittest discover native-headless/tests`. ABI tests require
Capstone, Unicorn and the configured NDK; packaged-code checks require a native
Android build first. Android unit tests cover stats math, preview geometry and
clone option persistence. With `MONKE_TEST_APK` pointing to a supplied supported
original APK, they additionally build/sign/check a floating headless clone and
verify all original DEX/assets/native bytes plus resource/icon resolution.
