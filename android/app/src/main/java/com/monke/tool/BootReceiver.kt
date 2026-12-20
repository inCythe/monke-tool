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
            }
            // On boot there are no running Roblox clients, so opening the UI
            // is harmless. On a package update (installing a new APK) the
            // clients are still running: opening Monke fullscreen would
            // background them and make Roblox end the game, so only start the
            // service and let the engine attach to the running clients.
            if (intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) {
                runCatching { Native.openMonke() }
            }
            runCatching { MonkeService.start(context) }
            pending.finish()
        }.apply { isDaemon = true }.start()
    }
}
