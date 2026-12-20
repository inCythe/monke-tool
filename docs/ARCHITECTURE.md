# Architecture

Monke Tool is a hybrid Android app: a Rust engine compiled as a native library
(`libmonke_app.so`) and a Kotlin/Jetpack Compose shell that owns the Android
lifecycle (activity, foreground service, notifications, boot receiver).

## Modules

### `engine/` (Rust, cdylib + desktop bin)

| File | Responsibility |
| --- | --- |
| `lib.rs` | eframe app entry (desktop) + shared setup, config load/save |
| `engine.rs` | monitoring loop, account state resolver (`decide`), executor heartbeat watch, rejoin/restart worker, launch queue |
| `device.rs` | root shell detection (`su`/`vu`), probe scripts, client state parsing, safe foreground switching (`am task focus`), launch sequence, logout, heartbeat Lua install/read |
| `state.rs` | `Shared` runtime state, logs, account labels, runtime-state export for dashboards |
| `model.rs` | `Account`, `Config`, `Status`, log entry types, JSON config |
| `jni_bridge.rs` | `Java_com_monke_tool_Native_*` functions called by Kotlin |
| `apis.rs` | HTTP agent, Discord webhook, Roblox users lookup |
| `notify.rs` | Android notifications via JNI |
| `theme.rs`, `icons.rs`, `ui.rs` | desktop eframe visuals and Lucide vector icons |

### `android/` (Kotlin, Compose)

| File | Responsibility |
| --- | --- |
| `MainActivity.kt` | Compose UI (Home, Accounts, Settings, Activity tabs), theme, account rows |
| `MonkeService.kt` | foreground service; starts the engine, keeps a status notification |
| `BootReceiver.kt` | restores `MonkeService` on boot / package update |
| `Native.kt` | `external fun` JNI surface |

## State model

- Every poll, the engine reads each client's newest log file
  (`/data/data/<pkg>/files/appData/logs/*_last.log`) plus the foreground
  activity. `ClientState` is `InGame`, `Teleporting`, `Backgrounded`,
  `Starting`, `Disconnected` or `Dead`.
- `decide()` is the single writer of the visible status, detail, timer and
  executor flag. Timers are monotonic (restart/launch/teleport/background) and
  resets are driven only by confirmed transitions.
- A client that is not running is rejoined via a safe sequence:
  foreground switch off the target (`am task focus` another task) →
  `am force-stop` → wait for the old task to disappear → VIEW deep link to
  `com.roblox.client.ActivityProtocolLaunch` with `roblox://placeID=<place>`.

## Executor heartbeat

1. On engine start `install_heartbeat_script` writes `monke_heartbeat.lua` into
   every autoexec folder it finds (`.../autoexec`, `.../Autoexec`, ...).
2. The Lua waits for `game:IsLoaded()` and `LocalPlayer`, then writes
   `monke_exec_<user>.json` (`t`, `counter`, `place`, `user`, `job`) every 0.5 s.
3. When a client joins a place, the engine arms an `ExecWatch` and polls the
   heartbeat files. A fresh beat marks the executor **loaded**. After 12 s of
   sustained silence it flips to **not loaded** and counts down `exec_wait_s`
   (extended while the client log is still active). On timeout the client is
   restarted.

## Joining the pieces

```
cargo apk build --release --lib   →  target/aarch64-linux-android/release/libmonke_app.so
copy that .so into android/app/src/main/jniLibs/arm64-v8a/
gradle assembleDebug              →  app-debug.apk (signed debug APK)
```

`Native.load()` calls `System.loadLibrary("monke_app")`; all engine state is
exposed as string-encoded records over JNI (`accounts`, `logs`, `telemetry`).
