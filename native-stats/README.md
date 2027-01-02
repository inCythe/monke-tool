# Native process stats fallback

Run `python build.py` with Rust's `aarch64-linux-android` target and Android NDK
27.2 installed. The script copies the release binary into the Android assets.
`cargo test --lib --offline` exercises UID request limits and status parsing.

The existing display helper supplies global metrics. If it cannot read client
processes, Monke starts this small read-only root broker once and sends one
batched UID request every two seconds while the UI is visible. There is no shell
launch per sample and no extra Java VM. An idle connection expires after 35 seconds.

The filesystem socket lives in Monke's private files directory, has mode 0600,
and authenticates the Monke app UID with SO_PEERCRED. Requests accept only app
UIDs, with at most 128 per batch. PID start times guard CPU deltas against reuse.
CPU is occupied logical cores; RAM is summed RSS, including shared pages.
Root/SELinux restrictions can still block metrics and are shown as unavailable.
