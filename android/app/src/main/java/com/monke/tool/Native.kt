package com.monke.tool

/**
 * Thin JNI surface over the Rust engine (`libmonke_app.so`).
 *
 * The Rust side owns the rejoin loop, root shell probing and client detection;
 * Kotlin owns everything that needs a Looper: the foreground service, the
 * notification and the floating overlay.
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

    /** Starts the engine; returns "" on success or a reason it refused. */
    external fun startEngine(): String

    external fun stopEngine(): String

    /** "online|total|rejoins|running(0/1)" — cheap snapshot for the UI. */
    external fun status(): String

    /** Most recent engine log line, for the dashboard ticker. */
    external fun lastLog(): String

    /** Cached root probe summary: "root via <shell>" or "no root (...)". */
    external fun rootStatus(): String

    /** Probe root again after the user grants it; returns the new summary. */
    external fun reprobeRoot(): String

    /** Records joined by U+001E, fields by U+001F: user, status, uptime, package. */
    external fun accounts(): String

    /** "avg|peak|used|total|load|diskUsed|diskTotal|clients" */
    external fun telemetry(): String

    /** Fast live metrics: "ramUsedMb|ramTotalMb|ramPct|cpuPct". */
    external fun liveTelemetry(): String

    /** Diagnostics: path, size and parse result of the saved config. */
    external fun debugConfig(): String

    /** Log entries: "at\u001flevel\u001fmsg" joined by U+001E. */
    external fun logs(): String

    /** The saved configuration as JSON. */
    external fun configJson(): String

    /** Persists a full config JSON; returns "" on success or the error. */
    external fun saveConfig(json: String): String

    /** Clients found signed in on this phone. */
    external fun detectAccounts(): String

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
    external fun logoutAllAccounts(): String
    external fun deleteAccount(user: String): String

    /** wm size / wm density override; 0 leaves that part alone. "" on success. */
    external fun applyDisplay(width: Int, height: Int, dpi: Int): String
    external fun autoDisplay(): String
    /** Reapply saved resolution only if the phone drifted from it. */
    external fun ensureDisplay(): String
    external fun resetDisplay(): String
    /** BootReceiver: open Monke via `am start com.monke.tool/.MainActivity`. */
    external fun openMonke(): String
    /** Current resumed activity component (launcher or package/activity). */
    external fun foregroundApp(): String
}
