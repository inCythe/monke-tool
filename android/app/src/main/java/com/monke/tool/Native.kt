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
}
