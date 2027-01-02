package com.monke.tool

import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.IBinder
import android.os.PowerManager
import android.util.Base64
import org.json.JSONObject
import java.io.File
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.spec.ECGenParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.concurrent.Executors
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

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
    override fun onCreate() {
        super.onCreate()
        // A sticky/boot restart can monitor clients without opening the UI.
        RenderAdapter.start(applicationContext)
        MemoryTrim.start(applicationContext)
    }


    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        RenderAdapter.start(applicationContext)
        MemoryTrim.start(applicationContext)
        val prefs = getSharedPreferences(PREFS, MODE_PRIVATE)
        when (intent?.action) {
            ACTION_STOP -> {
                prefs.edit().putBoolean(KEY_WANT_RUNNING, false).apply()
                // Stopping touches root shells; keep it off the main thread.
                engineQueue.execute {
                    runCatching { Native.stopEngine() }
                    stayAwake(this)
                    stopSelfResult(startId)
                }
                return START_NOT_STICKY
            }
            ACTION_START -> {
                // An old refusal would read as this start's.
                prefs.edit().putBoolean(KEY_WANT_RUNNING, true).remove(KEY_LAST_ERROR).apply()
                startEngine(resume = false, everyone = !intent.getBooleanExtra(EXTRA_CHOSEN, false))
            }
            ACTION_COMMAND -> {
                // The process may have been restarted just for this command:
                // pick monitoring back up if it was left on (no-op if running).
                if (prefs.getBoolean(KEY_WANT_RUNNING, false)) {
                    startEngine(resume = true)
                }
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
    private fun startEngine(resume: Boolean, everyone: Boolean = false) {
        engineQueue.execute {
            Native.load()
            if (everyone) runCatching { Native.watchAll() }
            // After an update Android may restart this service before the
            // receiver asks for a clean start; that must not adopt clients.
            val prefs = getSharedPreferences(PREFS, MODE_PRIVATE)
            val installed = packageManager.getPackageInfo(packageName, 0).lastUpdateTime
            val updated = prefs.getLong(KEY_STARTED_BUILD, 0L) != installed
            val again = resume && !updated
            // First: the clients' title bars, which are cut off, follow the phone's density.
            runCatching { Native.ensureDisplay() }
            // Before the first launch. A clean start closes the clients anyway.
            runCatching { Screens.ensure(this, resize = !again && !readStat().running) }
            val refusal = runCatching { Native.startEngine(again) }
                .getOrElse { it.message ?: "engine failed" }
            if (refusal.isNotEmpty()) {
                getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                    .putBoolean(KEY_WANT_RUNNING, false)
                    .putString(KEY_LAST_ERROR, refusal)
                    .apply()
                stayAwake(this)
                stopSelf()
            } else {
                prefs.edit().remove(KEY_LAST_ERROR).putLong(KEY_STARTED_BUILD, installed).apply()
                stayAwake(this)
                runCatching { OrientationOverlay.applyFromConfig(this) }
            }
        }
    }

    /**
     * One account/config command from outside the UI (the desktop dashboard
     * over a root shell): `am startservice -n com.monke.tool/.MonkeService
     * -a com.monke.tool.COMMAND --es op <op> [--es user <name>] --es id <id>`.
     * The engine code that the app's own buttons use does the work, so every
     * config write goes through the config lock. The result lands in `files/cmd/<id>` as `OK <msg>` or
     * `ERR <msg>`; the caller reads and deletes it. Op `settings` takes
     * `--es data <base64 JSON>` with only the keys to change; op `cookie` takes
     * a public key there and answers encrypted for it (see [sealFor]).
     */
    private fun runCommand(intent: Intent, startId: Int) {
        val op = intent.getStringExtra("op").orEmpty()
        val user = intent.getStringExtra("user").orEmpty()
        val id = intent.getStringExtra("id").orEmpty().filter { it.isLetterOrDigit() || it == '-' }.take(40)
        Thread {
            Native.load()
            var reply = "$op ${user.ifEmpty { "all" }}"
            if (op in OPENS) runCatching { Screens.ensure(this) }
            val err = runCatching {
                when (op) {
                    "launch" -> Native.launchAccount(user)
                    "stop" -> Native.stopAccount(user)
                    "rejoin" -> Native.rejoinAccount(user)
                    "kill" -> Native.killAccount(user)
                    "logout" -> Native.logoutAccount(user)
                    "delete" -> Native.deleteAccount(user)
                    "logout_all" -> Native.logoutAllAccounts()
                    // `user` is the package name for these.
                    "open_client" -> Native.openClient(user)
                    "close_client" -> Native.closeClient(user)
                    "open_all" -> Native.openAllClients(false)
                    "close_all" -> Native.closeAllClients()
                    "recheck" -> Native.checkAccount(user)
                    "sync" -> { Native.syncAccounts(); "" }
                    "cookie" -> {
                        val cookie = Native.accountCookie(user)
                        if (cookie.isEmpty()) "no saved login for $user"
                        else { reply = sealFor(intent.getStringExtra("data").orEmpty(), cookie); "" }
                    }
                    "settings" -> applySettings(intent.getStringExtra("data").orEmpty())
                    else -> "unknown op '$op'"
                }
            }.getOrElse { it.message ?: "failed" }
            if (id.isNotEmpty()) {
                runCatching {
                    val dir = File(filesDir, "cmd").apply { mkdirs() }
                    val tmp = File(dir, "$id.tmp")
                    tmp.writeText(if (err.isEmpty()) "OK $reply" else "ERR $err")
                    tmp.renameTo(File(dir, id))
                }
            }
            // A command alone must not keep the service alive.
            if (!getSharedPreferences(PREFS, MODE_PRIVATE).getBoolean(KEY_WANT_RUNNING, false)) stopSelfResult(startId)
        }.apply { isDaemon = true }.start()
    }

    /**
     * Encrypts [text] so only the holder of the private key to [publicKey]
     * (base64 SPKI, P-256) can read it: `our public key.iv.ciphertext`, all
     * base64. The reply can travel through a phone vendor's cloud.
     */
    private fun sealFor(publicKey: String, text: String): String {
        val theirs = KeyFactory.getInstance("EC")
            .generatePublic(X509EncodedKeySpec(Base64.decode(publicKey, Base64.DEFAULT)))
        val ours = KeyPairGenerator.getInstance("EC")
            .apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
        val secret = KeyAgreement.getInstance("ECDH")
            .apply { init(ours.private); doPhase(theirs, true) }.generateSecret()
        val key = SecretKeySpec(MessageDigest.getInstance("SHA-256").digest(secret), "AES")
        val iv = ByteArray(12).also { SecureRandom().nextBytes(it) }
        val body = Cipher.getInstance("AES/GCM/NoPadding")
            .apply { init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(128, iv)) }
            .doFinal(text.toByteArray())
        return listOf(ours.public.encoded, iv, body).joinToString(".") { Base64.encodeToString(it, Base64.NO_WRAP) }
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
        /** Only the accounts that were not stopped by their own button. */
        private const val EXTRA_CHOSEN = "chosen"
        const val ACTION_START = "com.monke.tool.START"
        const val ACTION_STOP = "com.monke.tool.STOP"
        const val ACTION_RESUME = "com.monke.tool.RESUME"
        const val ACTION_COMMAND = "com.monke.tool.COMMAND"

        /** Starts and stops run one at a time, in the order they were asked for. */
        private val engineQueue = Executors.newSingleThreadExecutor()

        /** Commands that open a client, which needs its screen first. */
        private val OPENS = setOf("launch", "rejoin", "logout", "logout_all", "open_client", "open_all")

        /** What the dashboard may change; never accounts or how the engine reaches the phone. */
        private val REMOTE_SETTINGS = setOf(
            "default_server", "kill_all_after_min", "kill_all_before_launch",
            "launch_timeout", "launch_wait_s", "launch_in_game_delay_s",
            "exec_check", "exec_wait_s", "check_ban", "check_locked",
            "client_height",
            "teleport_grace_s", "poll_secs", "low_mem_pct",
            "webhook_url", "webhook_interval_s", "webhook_ping", "webhook_accounts", "webhook_device",
            "webhook_events", "webhook_screenshot", "webhook_accounts_file", "webhook_cookies",
            "landscape", "screen_width", "screen_height", "screen_dpi",
        )

        fun wantRunning(ctx: Context): Boolean =
            ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_WANT_RUNNING, false)

        private var awake: PowerManager.WakeLock? = null

        /** Keeps the phone from sleeping while monitoring is on, if the settings say so. */
        @Synchronized
        fun stayAwake(ctx: Context) {
            runCatching {
                val on = wantRunning(ctx) && JSONObject(Native.configJson()).optBoolean("wake_lock", true)
                if (on == (awake != null)) return
                awake = if (on) {
                    ctx.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "monke:monitoring").apply { acquire() }
                } else {
                    awake?.release()
                    null
                }
            }
        }

        fun lastError(ctx: Context): String =
            ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY_LAST_ERROR, "") ?: ""

        /** Clean start (Start button, boot, update): closes the clients first. [everyone]: also accounts stopped one by one. */
        fun start(ctx: Context, everyone: Boolean) = send(ctx, ACTION_START) { putExtra(EXTRA_CHOSEN, !everyone) }

        /** Every account was stopped one by one: nothing that starts by itself may start them again. */
        fun allStopped(): Boolean = runCatching {
            val all = org.json.JSONObject(Native.configJson()).getJSONArray("accounts")
            all.length() > 0 && (0 until all.length()).all { all.getJSONObject(it).optBoolean("skip") }
        }.getOrDefault(false)

        fun stop(ctx: Context) = send(ctx, ACTION_STOP)

        /** Resume monitoring that was left on, adopting running clients.
         *  Does nothing when monitoring is off or the engine already runs. */
        fun resume(ctx: Context) {
            if (wantRunning(ctx)) send(ctx, ACTION_RESUME)
        }

        /** False when Android refused, as it can for an app in the background. */
        private fun send(ctx: Context, action: String, more: Intent.() -> Unit = {}): Boolean =
            runCatching { ctx.startService(Intent(ctx, MonkeService::class.java).setAction(action).apply(more)) }.isSuccess
    }
}
