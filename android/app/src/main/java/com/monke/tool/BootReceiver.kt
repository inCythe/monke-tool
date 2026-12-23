package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * After a reboot or an app update: reapplies the display settings, opens Monke
 * and starts monitoring.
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
            runCatching { Native.openMonke() }
            if (intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
                // The Roblox clients are still playing: adopt them, reset nothing.
                MonkeService.startAdopting(context)
            } else {
                // Boot: no client is running yet, so a fresh start is safe.
                MonkeService.start(context)
            }
            pending.finish()
        }.apply { isDaemon = true }.start()
    }
}
