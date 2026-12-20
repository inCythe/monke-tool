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
            // Always open the Monke UI via `am start MainActivity`, then
            // start monitoring.
            runCatching { Native.openMonke() }
            runCatching { MonkeService.start(context) }
            pending.finish()
        }.apply { isDaemon = true }.start()
    }
}
