package com.monke.tool

/**
 * Thin JNI surface over the Rust engine (`libmonke_app.so`).
 *
 * The Rust side owns the rejoin loop, root shell probing and client detection;
 * Kotlin owns everything that needs a Looper: the service and the orientation
 * overlay. Almost every call can reach a root shell, so call them off the main
 * thread.
 */
object Native {
    @Volatile
    private var loaded = false

    fun load(): Boolean {
        if (loaded) return true
        loaded = runCatching { System.loadLibrary("monke_app") }.isSuccess
        return loaded
    }

    external fun version(): String

    // A client on a screen of its own (test). All answer "OK …" or "ERR reason".
    external fun insideHelper(apk: String, secret: String, uid: Int): String
    /** "OK screens|what Android said" */
    external fun insideOpen(pkg: String, display: Int): String
    external fun insideJoin(pkg: String, display: Int): String
    /** "OK others open before|after" */
    external fun insideClose(pkg: String, display: Int): String
    /** "OK screens|last words of the helper" */
    external fun insideLook(pkg: String): String

    /**
     * Starts the engine; returns "" on success or a reason it refused.
     * `resume = true` adopts clients that are still running instead of
     * resetting them (process restart, APK update).
     */
    external fun startEngine(resume: Boolean): String

    external fun stopEngine(): String

    /** "online|total|rejoins|running(0/1)|sessionSecs" — cheap snapshot for the UI. */
    external fun status(): String

    /** Cached root probe summary: "root via <shell>" or "no root (...)". */
    external fun rootStatus(): String

    /** Probe root again after the user grants it; returns the new summary. */
    external fun reprobeRoot(): String

    /** Records joined by U+001E, fields by U+001F: user, status, uptime, package, exec, timer. */
    external fun accounts(): String

    /** Clients nobody is signed in to: package U+001F "Signed out" or "Closed", joined by U+001E. */
    external fun otherClients(): String
    /** Open or restart, and close, such a client. "" on success. */
    external fun openClient(pkg: String): String
    external fun closeClient(pkg: String): String
    /** Bring an open client, or all of them, in front of everything else. */
    external fun frontClient(pkg: String): String
    external fun frontAllClients(): String

    /** Whether a client covers the place of the panel. */
    external fun panelCovered(): Boolean

    /** Every client, signed in or not. Closed ones stay closed until someone opens them. */
    external fun openAllClients(signedOut: Boolean): String
    external fun closeAllClients(): String
    /** Keep Monke in front although "keep clients in front" is on, until a client is used. */
    /** Asks Roblox whether the account can play; "" when it answered. */
    external fun checkAccount(user: String): String

    /** Fast live metrics: "ramUsedMb|ramTotalMb|ramPct10|cpuPct". */
    external fun liveTelemetry(): String

    /** Log entries: "at\u001flevel\u001fmsg" joined by U+001E. */
    external fun logs(): String

    /** The saved configuration as JSON. */
    external fun configJson(): String

    /**
     * Merges a settings JSON object into the saved config. The `accounts`
     * key is ignored, so a settings save never undoes an account change.
     * Returns "" on success or the error.
     */
    external fun saveSettings(json: String): String

    /** Clients found signed in on this phone: "user\u001fuserId\u001fpackage" joined by U+001E. */
    external fun detectAccounts(): String

    /** Adds a scanned client to the config; "" on success. */
    external fun addAccount(user: String, userId: String, pkg: String): String

    /** Built-in defaults as JSON, for Restore defaults. */
    external fun defaultConfig(): String

    /** Reconcile saved accounts with the clients on this phone. */
    external fun syncAccounts(): String

    /** Manual per-account controls; "" on success, error text otherwise. */
    external fun launchAccount(user: String): String

    /** Opens Roblox itself, without joining the game. */
    external fun openAccount(user: String): String
    external fun stopAccount(user: String): String
    external fun rejoinAccount(user: String): String
    external fun killAccount(user: String): String
    external fun logoutAccount(user: String): String
    /** Saved login cookie, "" when there is none. Encrypt it before it leaves the app. */
    external fun accountCookie(user: String): String
    external fun logoutAllAccounts(): String
    external fun deleteAccount(user: String): String

    /** wm size / wm density override; 0 leaves that part alone. "" on success. */
    external fun applyDisplay(width: Int, height: Int, dpi: Int): String
    /** Reapply saved resolution only if the phone drifted from it. */
    external fun ensureDisplay(): String
    external fun resetDisplay(): String
    /** BootReceiver: open Monke via `am start com.monke.tool/.MainActivity`. */
    external fun openMonke(): String

    /** Newer release as JSON (code, name, size, notes), "" when up to date, "ERR reason" otherwise. */
    external fun checkUpdate(currentCode: Int): String
    /** Downloads and installs it; Android ends the app on success, else the reason comes back. */
    external fun installUpdate(currentCode: Int, dir: String): String
    /** Percent downloaded, 100 while installing. */
    external fun updateProgress(): Int
}
