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

    @Synchronized
    fun load(): Boolean {
        if (loaded) return true
        val now = runCatching { System.loadLibrary("monke_app") }.isSuccess
        // Before anything reads or writes the settings.
        if (now) Vault.open()
        loaded = now
        return now
    }

    /** The key for saved logins and the webhook URL, see [Vault]. */
    external fun unlock(key: ByteArray): Boolean
    /** Throws away what the lost key had encrypted; "" on success. */
    external fun dropSealed(): String

    external fun version(): String

    /** Prototype graphics control targets from fresh engine state; no shell calls. */
    external fun renderAdapterTargets(): String

    /** Sends one status message to the Discord webhook; empty on success. */
    external fun testWebhook(): String

    /** Sends accounts.txt to the Discord webhook; empty on success. */
    external fun sendAccountsFile(): String

    // The clients' own screens, see [Screens] and `screens.rs`.
    /** Starts the helper that owns them; "" or why it can't. */
    external fun screenHelper(apk: String, secret: String, uid: Int, build: Int): String
    /** What the helper wrote last. */
    external fun screenHelperWords(): String
    /** "package=number:WxH,…"; "" = being made, "off" = there are none. */
    external fun setScreens(spec: String)
    /** "width|height|density" from the settings. */
    external fun screenSize(): String
    /** "package=kind,…"; 0 = fills its screen, 1 = AppCloner's title bar, 2 = a floating Astral clone. */
    external fun installedClients(): String
    /** "package=l,t,r,b;…": where the clients' windows are on their screens. Runs a root command. */
    external fun clientWindows(): String
    /** Adds a line to Activity. */
    external fun note(text: String, bad: Boolean)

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

    /** Records joined by U+001E, fields by U+001F: user, status, uptime, package, exec, timer, open, outside. */
    external fun accounts(): String

    /** Clients nobody is signed in to: package, "Signed out" or "Closed", outside; U+001F and U+001E. */
    external fun otherClients(): String
    /** Open or restart, and close, such a client. "" on success. */
    external fun openClient(pkg: String): String
    external fun closeClient(pkg: String): String
    /** Every client, signed in or not. Closed ones stay closed until someone opens them. */
    external fun openAllClients(signedOut: Boolean): String
    external fun closeAllClients(): String
    /** Removes such a client from the phone, with its data. */
    external fun uninstallClient(pkg: String): String

    // The Client Cloner's work as root (cloner.rs). "" on success, else the reason.
    /** APKs to clone from: kind ("app" or "file"), path, bytes, changed (epoch seconds), version or ""; U+001F and U+001E. */
    external fun cloneSources(): String
    /** Copies an APK into the file [to], which Monke has made. */
    external fun fetchApk(path: String, to: String): String
    /** Installs a finished clone over an older one of the same package. */
    external fun installClone(apk: String, pkg: String): String
    /** Copies a finished clone to Download/Monke Clones/[name].apk. */
    external fun saveClone(apk: String, name: String): String
    /** Puts the newest Roblox logs of a client, without logins, into [dir] of Monke. How many, or "ERR reason". */
    external fun collectLogs(pkg: String, dir: String): String
    /** Deletes the Roblox logs of the clients [pkgs], spaces between them. How many, or "ERR reason". */
    external fun clearLogs(pkgs: String): String
    /** Empties the Activity page and its file. "" or the reason. */
    external fun clearActivity(): String
    /** Copies Activity, also from before Monke's last restart, to the file [to] of Monke. "" or the reason. */
    external fun saveActivity(to: String): String
    /** Copies [zip] to Download/Monke Logs/[name].zip. */
    external fun saveLogs(zip: String, name: String): String
    /** Download/clones.json, or "ERR reason". */
    external fun readCloneSet(): String
    /** Copies [file] to Download/clones.json. */
    external fun saveCloneSet(file: String): String
    /** Asks Roblox whether the account can play; "" when it answered. */
    external fun checkAccount(user: String): String
    /** A random avatar, or the one from before [back]; for all accounts when [user] is "". "" when all went well. */
    external fun changeAvatar(user: String, back: Boolean): String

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
    /** Monitoring for one account. Besides "" and errors: "!start" / "!stop" when monitoring itself has to start or stop. */
    external fun watchAccount(user: String, on: Boolean): String
    /** The next start of monitoring takes every account. */
    external fun watchAll(): String
    external fun killAccount(user: String): String
    external fun logoutAccount(user: String): String
    external fun loginCookie(pkg: String, cookie: String): String
    external fun startStatsBroker(executable: String, socket: String, uid: Int, build: Int): String
    /** Saved login cookie, "" when there is none. Encrypt it before it leaves the app. */
    external fun accountCookie(user: String): String
    external fun logoutAllAccounts(): String
    external fun deleteAccount(user: String): String

    /** wm size / wm density override; 0 leaves that part alone. "" on success. */
    external fun applyDisplay(width: Int, height: Int, dpi: Int): String
    /** Reapply saved resolution only if the phone drifted from it. */
    /** Has Android turn Monke into machine code; "" or why not. Takes up to a few minutes. */
    @JvmStatic external fun compileApp(): String
    external fun ensureDisplay(): String
    external fun resetDisplay(): String
    /** BootReceiver: open Monke via `am start com.monke.tool/.MainActivity`. */
    external fun openMonke(): String

    /** Every published version, newest first: JSON array of code, name, size, notes; else "ERR reason". */
    external fun versions(): String
    /** Downloads and installs one, newer or older; Android ends the app on success, else the reason comes back. */
    external fun installVersion(code: Int, dir: String): String
    /** Percent downloaded, 100 while installing. */
    external fun updateProgress(): Int
}
