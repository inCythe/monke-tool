package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Reapplies the saved resolution / density / landscape lock after a reboot or
 * app update, even when the Monke UI is not opened.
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
            if (intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
                // APK update: the Roblox clients are still playing. Do not open
                // Monke and do not reset anything; if monitoring was on before
                // the update, resume it and adopt the running clients.
                MonkeService.resume(context)
            } else {
                // Boot: no client is running yet, so a fresh start is safe.
                runCatching { Native.openMonke() }
                MonkeService.start(context)
            }
            pending.finish()
        }.apply { isDaemon = true }.start()
    }
}
