package com.monke.tool

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Keeps the process alive and visible while the user watches Roblox.
 *
 * The engine itself lives in Rust; this service exists so Android treats the
 * app as foreground work and does not freeze or kill it, and so the live
 * status can be shown in the shade while the dashboard is paused.
 */
class MonkeService : Service() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    override fun onCreate() {
        super.onCreate()
        createChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                    .putBoolean(KEY_WANT_RUNNING, false).apply()
                // Killing the clients takes a few shell round-trips; keep that
                // off the main thread so the service never ANRs.
                Thread {
                    runCatching { Native.stopEngine() }
                    stopSelf()
                }.apply { isDaemon = true }.start()
                return START_NOT_STICKY
            }
        }

        startForeground(
            NOTIFICATION_ID,
            buildNotification("Starting", "preparing engine"),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
        )
        getSharedPreferences(PREFS, MODE_PRIVATE).edit()
            .putBoolean(KEY_WANT_RUNNING, true).apply()

        Native.load()
        val refusal = runCatching { Native.startEngine() }.getOrElse { it.message ?: "engine failed" }
        if (refusal.isNotEmpty()) {
            getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                .putBoolean(KEY_WANT_RUNNING, false).apply()
            notify("Monke Tool", refusal)
            stopSelf()
            return START_NOT_STICKY
        }

        scope.launch { runCatching { Native.ensureDisplay() } }
        scope.launch { ticker() }
        return START_STICKY
    }

    /** Refresh the ongoing notification with live counts once a minute. */
    private suspend fun ticker() {
        var ticks = 0
        while (true) {
            delay(10_000)
            ticks++
            // Keep the saved resolution/landscape rotation pinned even while
            // the app UI is closed and only the monitor service is running.
            if (ticks % 3 == 0) runCatching { Native.ensureDisplay() }
            val (online, total, rejoins, running) = parse(Native.status())
            if (running == 0) {
                getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                    .putBoolean(KEY_WANT_RUNNING, false).apply()
                stopSelf()
                return
            }
            if (ticks % 6 == 0) {
                val mgr = getSystemService(NotificationManager::class.java)
                mgr.notify(NOTIFICATION_ID, buildNotification("$online/$total online", "$rejoins rejoins · monitoring"))
            }
        }
    }

    private fun parse(s: String): List<Int> {
        val parts = s.split("|").mapNotNull { it.trim().toIntOrNull() }
        return if (parts.size >= 4) parts else listOf(0, 0, 0, 0)
    }

    private fun createChannel() {
        val mgr = getSystemService(NotificationManager::class.java)
        mgr.createNotificationChannel(
            NotificationChannel(CHANNEL, "Monitoring", NotificationManager.IMPORTANCE_MIN).apply {
                setShowBadge(false)
                enableVibration(false)
            }
        )
    }

    private fun buildNotification(title: String, body: String): Notification {
        val open = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return Notification.Builder(this, CHANNEL)
            .setContentTitle(title)
            .setContentText(body)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(open)
            .build()
    }

    private fun notify(title: String, body: String) {
        val mgr = getSystemService(NotificationManager::class.java)
        mgr.notify(
            NOTIFICATION_ID + 1,
            Notification.Builder(this, CHANNEL)
                .setContentTitle(title)
                .setContentText(body)
                .setSmallIcon(android.R.drawable.stat_notify_error)
                .setAutoCancel(true)
                .build(),
        )
    }

    override fun onDestroy() {
        // Never stop the engine here: Android can tear a service down on its
        // own (memory, task removal) while monitoring should keep running.
        // Stopping is explicit, via ACTION_STOP from the UI.
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val PREFS = "monke_prefs"
        const val KEY_WANT_RUNNING = "want_running"
        const val CHANNEL = "monke_monitor"
        const val NOTIFICATION_ID = 41
        const val ACTION_STOP = "com.monke.tool.STOP"

        fun start(ctx: android.content.Context) {
            val i = Intent(ctx, MonkeService::class.java)
            ctx.startForegroundService(i)
        }

        fun stop(ctx: android.content.Context) {
            // Deliver ACTION_STOP so the engine is shut down explicitly.
            ctx.startService(Intent(ctx, MonkeService::class.java).setAction(ACTION_STOP))
        }
    }
}
