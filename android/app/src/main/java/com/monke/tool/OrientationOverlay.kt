package com.monke.tool

import android.content.Context
import android.content.pm.ActivityInfo
import android.graphics.Color
import android.graphics.PixelFormat
import android.os.Build
import android.view.Gravity
import android.view.View
import android.view.WindowManager

/**
 * Forces landscape through a 1x1 transparent overlay window.
 * The window's requested orientation becomes the display orientation, so
 * every app (including the launcher) gets the full landscape configuration
 * without wm size/rotation overrides.
 */
object OrientationOverlay {
    private var view: View? = null

    /**
     * Main thread. Leaves a lock that is up alone: without it the screen turns
     * to portrait at once, and this runs whenever Monke comes to the front.
     */
    fun show(ctx: Context) {
        if (view?.parent != null) return
        val app = ctx.applicationContext
        val wm = app.getSystemService(Context.WINDOW_SERVICE) as WindowManager
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        } else {
            @Suppress("DEPRECATION")
            WindowManager.LayoutParams.TYPE_PHONE
        }
        val p = WindowManager.LayoutParams(
            1, 1, type,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE,
            PixelFormat.TRANSLUCENT,
        )
        p.gravity = Gravity.TOP or Gravity.START
        p.screenOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        val v = View(app).apply { setBackgroundColor(Color.TRANSPARENT) }
        runCatching { wm.addView(v, p) }.onSuccess { view = v }
    }

    fun hide(ctx: Context) {
        val v = view ?: return
        val wm = ctx.applicationContext.getSystemService(Context.WINDOW_SERVICE) as WindowManager
        runCatching { wm.removeView(v) }
        view = null
    }

    /** Shows or hides the overlay from the saved `landscape` config flag. */
    fun applyFromConfig(ctx: Context) {
        Native.load()
        val on = runCatching {
            org.json.JSONObject(Native.configJson()).optBoolean("landscape", true)
        }.getOrDefault(true)
        android.os.Handler(android.os.Looper.getMainLooper()).post {
            if (on) show(ctx) else hide(ctx)
        }
    }
}
