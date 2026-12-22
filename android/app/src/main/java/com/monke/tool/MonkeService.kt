package com.monke.tool

import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.IBinder

/**
 * Keeps the process alive while monitoring is on. No notification: the
 * service runs as a plain background service and the engine holds its own
 * partial wake lock (deviceidle whitelist is applied when monitoring starts).
 */
class MonkeService : Service() {

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_ORIENTATION) {
            val orientation = intent.getIntExtra(EXTRA_ORIENTATION, -1)
            if (orientation < 0) {
                OrientationOverlay.hide(this)
                stopSelf()
            } else {
                OrientationOverlay.show(this, orientation)
            }
            return START_NOT_STICKY
        }
        if (intent?.action == ACTION_STOP) {
            getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                .putBoolean(KEY_WANT_RUNNING, false).apply()
            // Stopping touches root shells; keep it off the main thread so the
            // UI stays responsive.
            Thread {
                runCatching { Native.stopEngine() }
                stopSelf()
            }.apply { isDaemon = true }.start()
            return START_NOT_STICKY
        }

        getSharedPreferences(PREFS, MODE_PRIVATE).edit()
            .putBoolean(KEY_WANT_RUNNING, true).apply()
        // Native.startEngine() runs root-shell probes and an account scan, so
        // it must never block the main thread.
        Thread {
            Native.load()
            val refusal = runCatching { Native.startEngine() }.getOrElse { it.message ?: "engine failed" }
            if (refusal.isNotEmpty()) {
                getSharedPreferences(PREFS, MODE_PRIVATE).edit()
                    .putBoolean(KEY_WANT_RUNNING, false).apply()
                stopSelf()
            } else {
                runCatching { Native.ensureDisplay() }
            }
        }.apply { isDaemon = true }.start()
        return START_STICKY
    }

    override fun onDestroy() {
        // Never stop the engine here: Android can tear a service down on its
        // own while monitoring should keep running. Stopping is explicit via
        // ACTION_STOP.
        OrientationOverlay.hide(this)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val PREFS = "monke_prefs"
        const val KEY_WANT_RUNNING = "want_running"
        const val ACTION_STOP = "com.monke.tool.STOP"
        const val ACTION_ORIENTATION = "com.monke.tool.ORIENTATION"
        const val EXTRA_ORIENTATION = "orientation"

        fun setOrientation(ctx: Context, orientation: Int) {
            ctx.startService(
                Intent(ctx, MonkeService::class.java)
                    .setAction(ACTION_ORIENTATION)
                    .putExtra(EXTRA_ORIENTATION, orientation),
            )
        }

        fun start(ctx: Context) {
            ctx.startService(Intent(ctx, MonkeService::class.java))
        }

        fun stop(ctx: Context) {
            ctx.startService(Intent(ctx, MonkeService::class.java).setAction(ACTION_STOP))
        }
    }
}
