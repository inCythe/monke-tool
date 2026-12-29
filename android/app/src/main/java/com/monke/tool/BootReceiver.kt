package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * After a reboot or an app update: reapplies the display settings, starts
 * monitoring from scratch and opens Monke.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        Thread {
            runCatching {
                Native.load()
                Native.ensureDisplay()
                OrientationOverlay.applyFromConfig(context)
            }
            // A clean start: running clients are closed and launched again.
            // Before opening Monke, whose activity asks to resume.
            if (!MonkeService.allStopped()) MonkeService.start(context, everyone = false)
            runCatching { Native.openMonke() }
            pending.finish()
        }.apply { isDaemon = true }.start()
    }
}
