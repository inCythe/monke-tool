# Explicit per-client session login

Build with `python build.py --monke-apk <signed-monke.apk>`. The builder verifies
the controller APK certificate and embeds its public SHA-256 signer pin in
`android/app/src/main/assets/cloner/login.dex`.

New clones include this provider. Existing full APKs signed with the cloner's
public AOSP test key can receive the provider as a same-key update, preserving
their payloads and app data. Original APKs with a different certificate cannot
be updated this way; create a new clone instead. Split installs are unsupported.

Only the pinned Monke package/signature or the client's own UID can call it.
Monke checks the input format and saves the explicitly supplied session to the
selected client, which authenticates normally when reopened. There is no mandatory
web preflight: a 403 from that separate request previously blocked all imports.
No cookie enters a shell command,
filename or log. The dialog masks input and blocks screen capture.

The provider uses standard Android CookieManager, flushes the cookie store,
preserves unrelated appStorage.json settings and removes stale UserId, Username and
DisplayName plus matching identity preferences. Roblox writes authenticated identity
itself. Saving a cookie does not establish a login. It replaces the selected client's
cookie store. Monke stops and reopens that client to discard cached identity.
Existing account export settings still apply after Monke discovers the account.

Provider protocol 2 supports client-led authentication. Known 0.15.4 login DEX
payloads are replaced in place during an upgrade, without duplicate classes or
providers. Unknown implementations are rejected. The dialog uses Monke's panel,
input and button styles, with errors inline and screen capture disabled.

APK preservation tests verify packaging and same-key updates. Actual session
acceptance depends on the client build and needs phone testing; these tests do
not claim to establish an authenticated game session or bypass Roblox upgrades.
