package com.monke.tool

import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.IBinder
import android.util.Base64
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

/**
 * Keeps the process alive while monitoring is on. No notification: the
 * service runs as a plain background service and the engine holds its own
 * partial wake lock (deviceidle whitelist is applied when monitoring starts).
 *
 * `want_running` records whether the user left monitoring on. When Android
 * kills the process (memory pressure) and restarts this sticky service,
 * monitoring is resumed in place: clients that are still in a game are
 * adopted. Every other start (Start button, boot, APK update) closes all
 * clients and launches them again; Stop closes them.
 */
class MonkeService : Service() {

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val prefs = getSharedPreferences(PREFS, MODE_PRIVATE)
        when (intent?.action) {
            ACTION_STOP -> {
                prefs.edit().putBoolean(KEY_WANT_RUNNING, false).apply()
                // Stopping touches root shells; keep it off the main thread.
                engineQueue.execute {
                    runCatching { Native.stopEngine() }
                    stopSelfResult(startId)
                }
                return START_NOT_STICKY
            }
            ACTION_START -> {
                prefs.edit().putBoolean(KEY_WANT_RUNNING, true).apply()
                startEngine(resume = false)
            }
            ACTION_COMMAND -> {
                // The process may have been restarted just for this command:
                // pick monitoring back up if it was left on (no-op if running).
                if (prefs.getBoolean(KEY_WANT_RUNNING, false)) startEngine(resume = true)
                runCommand(intent, startId)
                return if (prefs.getBoolean(KEY_WANT_RUNNING, false)) START_STICKY else START_NOT_STICKY
            }
            else -> {
                // Sticky restart after a process kill (null intent) or an
                // explicit resume: only if monitoring was left on.
                if (!prefs.getBoolean(KEY_WANT_RUNNING, false)) {
                    stopSelf()
                    return START_NOT_STICKY
                }
                startEngine(resume = true)
            }
        }
        return START_STICKY
    }

    /** Native.startEngine() runs root-shell probes and an account scan, so it
     *  must never block the main thread. */
    private fun startEngine(resume: Boolean) {
        engineQueue.execute {
            Native.load()
            // After an update Android may restart this service before the
            // receiver asks for a clean start; that must not adopt clients.
            val prefs = getSharedPreferences(PREFS, MODE_PRIVATE)
            val installed = packageManager.getPackageInfo(packageName, 0).lastUpdateTime
            val updated = prefs.getLong(KEY_STARTED_BUILD, 0L) != installed
            val refusal = runCatching { Native.startEngine(resume && !updated) }
                .getOrElse { it.message ?: "engine failed" }
            if (refusal.isNotEmpty()) {
                getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                    .putBoolean(KEY_WANT_RUNNING, false)
                    .putString(KEY_LAST_ERROR, refusal)
                    .apply()
                stopSelf()
            } else {
                prefs.edit().remove(KEY_LAST_ERROR).putLong(KEY_STARTED_BUILD, installed).apply()
                runCatching { Native.ensureDisplay() }
                runCatching { OrientationOverlay.applyFromConfig(this) }
            }
        }
    }

    /**
     * One account/config command from outside the UI (the desktop dashboard
     * over a root shell): `am startservice -n com.monke.tool/.MonkeService
     * -a com.monke.tool.COMMAND --es op <op> [--es user <name>] --es id <id>`.
     * The engine code that the app's own buttons use does the work, so every
     * kill goes through the foreground guard and every config write through
     * the config lock. The result lands in `files/cmd/<id>` as `OK <msg>` or
     * `ERR <msg>`; the caller reads and deletes it. Op `settings` takes
     * `--es data <base64 JSON>` with only the keys to change.
     */
    private fun runCommand(intent: Intent, startId: Int) {
        val op = intent.getStringExtra("op").orEmpty()
        val user = intent.getStringExtra("user").orEmpty()
        val id = intent.getStringExtra("id").orEmpty().filter { it.isLetterOrDigit() || it == '-' }.take(40)
        Thread {
            Native.load()
            val err = runCatching {
                when (op) {
                    "launch" -> Native.launchAccount(user)
                    "stop" -> Native.stopAccount(user)
                    "rejoin" -> Native.rejoinAccount(user)
                    "kill" -> Native.killAccount(user)
                    "logout" -> Native.logoutAccount(user)
                    "delete" -> Native.deleteAccount(user)
                    "logout_all" -> Native.logoutAllAccounts()
                    "sync" -> { Native.syncAccounts(); "" }
                    "settings" -> applySettings(intent.getStringExtra("data").orEmpty())
                    else -> "unknown op '$op'"
                }
            }.getOrElse { it.message ?: "failed" }
            if (id.isNotEmpty()) {
                runCatching {
                    val dir = File(filesDir, "cmd").apply { mkdirs() }
                    val tmp = File(dir, "$id.tmp")
                    tmp.writeText(if (err.isEmpty()) "OK $op ${user.ifEmpty { "all" }}" else "ERR $err")
                    tmp.renameTo(File(dir, id))
                }
            }
            // A command alone must not keep the service alive.
            if (!getSharedPreferences(PREFS, MODE_PRIVATE).getBoolean(KEY_WANT_RUNNING, false)) stopSelfResult(startId)
        }.apply { isDaemon = true }.start()
    }

    /** Saves the given settings and applies the ones that act on the phone. */
    private fun applySettings(data: String): String {
        val changes = JSONObject(String(Base64.decode(data, Base64.DEFAULT)))
        if (changes.length() == 0) return "no settings given"
        changes.keys().forEach { if (it !in REMOTE_SETTINGS) return "unknown setting '$it'" }
        val err = Native.saveSettings(changes.toString())
        if (err.isNotEmpty()) return err
        if (changes.has("landscape")) OrientationOverlay.applyFromConfig(this)
        if (changes.keys().asSequence().any { it.startsWith("screen_") }) {
            val cfg = JSONObject(Native.configJson())
            val w = cfg.optInt("screen_width")
            val h = cfg.optInt("screen_height")
            // 0 means "leave the display alone", same as in the app.
            if (w > 0 && h > 0) return Native.applyDisplay(w, h, cfg.optInt("screen_dpi"))
        }
        return ""
    }

    override fun onDestroy() {
        // Never stop the engine here: Android can tear a service down on its
        // own while monitoring should keep running. Stopping is explicit via
        // ACTION_STOP.
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val PREFS = "monke_prefs"
        const val KEY_WANT_RUNNING = "want_running"
        /** Why the last start was refused (no root, no accounts), for the UI. */
        const val KEY_LAST_ERROR = "last_error"
        /** Install time of the build that last started monitoring. */
        private const val KEY_STARTED_BUILD = "started_build"
        const val ACTION_START = "com.monke.tool.START"
        const val ACTION_STOP = "com.monke.tool.STOP"
        const val ACTION_RESUME = "com.monke.tool.RESUME"
        const val ACTION_COMMAND = "com.monke.tool.COMMAND"

        /** Starts and stops run one at a time, in the order they were asked for. */
        private val engineQueue = Executors.newSingleThreadExecutor()

        /** What the dashboard may change; never accounts or how the engine reaches the phone. */
        private val REMOTE_SETTINGS = setOf(
            "default_server", "kill_all_after_min", "kill_all_before_launch",
            "launch_timeout", "launch_wait_s", "launch_in_game_delay_s",
            "exec_check", "exec_wait_s", "focus_guard", "check_ban",
            "teleport_grace_s", "poll_secs", "low_mem_pct",
            "webhook_url", "webhook_interval_s", "webhook_ping", "webhook_accounts", "webhook_device",
            "webhook_events", "webhook_screenshot", "webhook_accounts_file", "webhook_cookies",
            "landscape", "screen_width", "screen_height", "screen_dpi",
        )

        fun wantRunning(ctx: Context): Boolean =
            ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_WANT_RUNNING, false)

        fun lastError(ctx: Context): String =
            ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY_LAST_ERROR, "") ?: ""

        /** Clean start (Start button, boot, update): closes every client first. */
        fun start(ctx: Context) = send(ctx, ACTION_START)

        fun stop(ctx: Context) = send(ctx, ACTION_STOP)

        /** Resume monitoring that was left on, adopting running clients.
         *  Does nothing when monitoring is off or the engine already runs. */
        fun resume(ctx: Context) {
            if (wantRunning(ctx)) send(ctx, ACTION_RESUME)
        }

        private fun send(ctx: Context, action: String) {
            runCatching {
                ctx.startService(Intent(ctx, MonkeService::class.java).setAction(action))
            }
        }
    }
}
