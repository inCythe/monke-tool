# Native process stats fallback

Run `python build.py` with Rust's `aarch64-linux-android` target and Android NDK
27.2 installed. The script copies the release binary into the Android assets.
`cargo test --lib --offline` exercises UID request limits and status parsing.

The existing display helper supplies global metrics. If it cannot read client
processes, Monke starts this small root broker once and sends one
batched UID request every two seconds while the UI is visible. There is no shell
launch per sample and no extra Java VM. An idle connection expires after 35 seconds.

The filesystem socket lives in Monke's private files directory, has mode 0600,
and authenticates the Monke app UID with SO_PEERCRED. Requests accept only app
UIDs, with at most 128 per batch. PID start times guard CPU deltas against reuse.
The internal samples are occupied logical cores and summed RSS, including shared
pages. UI bars normalize these to total device CPU capacity and physical memory.
Root/SELinux restrictions can still block metrics and are shown as unavailable.

## Optional RAM trimming

Off by default. Only an explicit, authenticated trim request enables reclaim;
ordinary stats requests remain read-only. One client UID is accepted per trim.
Its process UID/start time is rechecked, and only readable private non-executable
maps are selected, excluding device mappings and stacks. Each batch covers at most
16 ranges and rotates through eligible regions rather than retrying the same prefix.

Gentle targets 1024 MiB (16 MiB advice per 90 seconds); Balanced 768 MiB
(32 MiB/60 s); Strong 512 MiB (64 MiB/30 s). Custom accepts 128–16384 MiB
(32 MiB/60 s). These are soft RSS targets, not working-set guarantees or hard caps.
Clients take turns, at most one batch every 10 seconds. Live stats baselines are
kept separate from these background observations.

The broker tries Linux process_madvise(MADV_PAGEOUT), requiring a suitable kernel
and permissions. Older Android kernels may expose bounded address-range reclaim
through /proc/PID/reclaim. It never falls back to unbounded `all`/`anon` commands,
global drop_caches, process kills, or swap/ZRAM/KSM changes. No memory contents
are read; the kernel decides reclaimability and preserves data for later access.
Status distinguishes advised bytes from observed immediate RSS reduction; pages
may remain resident or return as the game needs them.

Smart pause is optional and on by default: fresh game FPS must meet its threshold,
available memory must exceed max(256 MiB, 10% of RAM), and I/O must not be busy.
I/O uses PSI averages (some >=10%, full >=1%) or disk busy-time deltas >=70%.
Missing game/required system telemetry pauses work. FPS depends on the existing
heartbeat; startup/game transitions pause as well. No shell is launched per turn.
While enabled, a small background observation every 10 s keeps the broker alive;
when disabled it returns to its normal idle timeout. Actual farming/CPU/RAM effects
require phone testing, since reclaim may cause page-in work later.

Kernel API references: [process_madvise](https://man7.org/linux/man-pages/man2/process_madvise.2.html),
[Android range reclaim ABI](https://android.googlesource.com/kernel/msm/+/a349fc2145ffc84dd63f95e8c691975ab7481818/fs/proc/task_mmu.c).
