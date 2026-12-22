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
            // On boot there are no running Roblox clients, so opening the UI
            // and starting monitoring is fine. On a package update (installing
            // a new APK) the clients are still running: do NOT open Monke and
            // do NOT auto-start monitoring (Start monitoring foregrounds Monke
            // and kills/relaunches every client), so the clients keep playing
            // untouched until the user starts monitoring.
            if (intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) {
                runCatching { Native.openMonke() }
                runCatching { MonkeService.start(context) }
            }
            pending.finish()
        }.apply { isDaemon = true }.start()
    }
}
