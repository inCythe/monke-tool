# Explicit per-client session login

Build with `python build.py --monke-apk <signed-monke.apk>`. The builder verifies
the controller APK certificate and embeds its public SHA-256 signer pin in
`android/app/src/main/assets/cloner/login.dex`.

New clones include this provider. Existing full APKs signed with the cloner's
public AOSP test key can receive the provider as a same-key update, preserving
their payloads and app data. Original APKs with a different certificate cannot
be updated this way; create a new clone instead. Split installs are unsupported.

Only the pinned Monke package/signature or the client's own UID can call it.
Monke validates an explicitly supplied session using Roblox's authenticated-user
HTTPS endpoint before changing the client. No cookie enters a shell command,
filename or log. The dialog masks input and blocks screen capture.

The provider uses standard Android CookieManager, flushes the cookie store,
preserves unrelated appStorage.json settings and writes UserId, Username and
DisplayName plus matching identity preferences. It replaces the selected client's
cookie store. Monke stops and reopens that client to discard cached identity.
Existing account export settings still apply after Monke discovers the account.

APK preservation tests verify packaging and same-key updates. Actual session
acceptance depends on the client build and needs phone testing; these tests do
not claim to establish an authenticated game session or bypass Roblox upgrades.
