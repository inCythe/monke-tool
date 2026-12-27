package com.monke.tool

import android.annotation.SuppressLint
import android.content.ContextWrapper
import android.content.Intent
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.os.Binder
import android.os.Bundle
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.Process
import android.os.SystemClock
import android.system.Os
import android.view.InputDevice
import android.view.InputEvent
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import java.lang.reflect.InvocationTargetException
import kotlin.system.exitProcess

/**
 * Owns the extra screen for [Inside] and passes touches on to it. Not part of
 * the app's process: a root shell starts it with `app_process`, and it goes on
 * as Android's system user. A screen owned by a normal app would not do:
 * Android 10 sends activities that Roblox opens itself back to the main screen.
 *
 * It ends when Monke's process ends. Only Monke's own user may talk to it.
 */
@SuppressLint("PrivateApi", "DiscouragedPrivateApi", "BlockedPrivateApi", "SoonBlockedPrivateApi")
internal object InsideHelper {
    const val HELLO = "com.monke.tool.INSIDE_HELPER"
    const val START = 1
    const val SURFACE = 2
    const val TOUCH = 3
    const val KEY = 4
    const val STATE = 5
    const val STOP = 6

    private const val SYSTEM = 1000

    /** args: root|run, the secret Monke knows it by, Monke's user id. */
    @JvmStatic
    fun main(args: Array<String>) {
        try {
            if (args[0] == "root") becomeSystem(args)
            Looper.prepareMainLooper()
            hello(Remote(args[2].toInt()), args[1])
            println("ready as user ${Process.myUid()}")
            Looper.loop()
        } catch (e: Throwable) {
            println("helper: ${reason(e)}")
            exitProcess(1)
        }
    }

    /** Starts itself again as the system user, so Android never sees root behind the screen. */
    private fun becomeSystem(args: Array<String>) {
        Os.setgid(SYSTEM)
        Os.setuid(SYSTEM)
        val env = System.getenv().map { "${it.key}=${it.value}" }.toTypedArray()
        Os.execve(
            "/system/bin/app_process",
            arrayOf("app_process", "/system/bin", "com.monke.tool.InsideHelper", "run", args[1], args[2]),
            env,
        )
    }

    fun reason(e: Throwable): String {
        val cause = (e as? InvocationTargetException)?.targetException ?: e
        return "${cause.javaClass.simpleName}: ${cause.message.orEmpty()}".take(160)
    }

    /** Sends the binder to Monke. The call's parameters differ by Android version. */
    private fun hello(binder: IBinder, secret: String) {
        val intent = Intent(HELLO).setPackage("com.monke.tool").addFlags(Intent.FLAG_RECEIVER_FOREGROUND)
            .putExtras(Bundle().apply { putString("secret", secret); putBinder("binder", binder) })
        val am = Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null)!!
        val all = Class.forName("android.app.IActivityManager").methods
        val send = all.find { it.name == "broadcastIntentWithFeature" } ?: all.first { it.name == "broadcastIntent" }
        // The numbers are, in order: result code, app op (none), user.
        val numbers = ArrayDeque(listOf(0, -1, 0))
        val values = send.parameterTypes.map { t ->
            when (t) {
                Intent::class.java -> intent
                Int::class.javaPrimitiveType -> numbers.removeFirstOrNull() ?: 0
                Boolean::class.javaPrimitiveType -> false
                else -> null
            }
        }
        send.invoke(am, *values.toTypedArray())
    }

    private class Remote(private val monke: Int) : Binder() {
        private var display: VirtualDisplay? = null
        private var number = -1
        private var downAt = 0L
        private var sent = 0
        private var error = ""

        private val input: Any
        private val inject: java.lang.reflect.Method
        private val setDisplay = InputEvent::class.java.getMethod("setDisplayId", Int::class.javaPrimitiveType)

        init {
            val type = Class.forName("android.hardware.input.InputManager")
            input = type.getMethod("getInstance").invoke(null)!!
            inject = type.getMethod("injectInputEvent", InputEvent::class.java, Int::class.javaPrimitiveType)
        }

        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            if (code !in START..STOP) return super.onTransact(code, data, reply, flags)
            if (getCallingUid() != monke) return false
            // What follows is the helper's own doing, not Monke's.
            val caller = clearCallingIdentity()
            val answer = try {
                synchronized(this) { handle(code, data) }
            } catch (e: Throwable) {
                reason(e).also { error = it }.let { "ERR $it" }
            } finally {
                restoreCallingIdentity(caller)
            }
            reply?.writeString(answer)
            return true
        }

        private fun handle(code: Int, data: Parcel): String {
            when (code) {
                START -> {
                    val (w, h, dpi) = List(3) { data.readInt() }
                    val surface = Surface.CREATOR.createFromParcel(data)
                    data.readStrongBinder().linkToDeath({ exitProcess(0) }, 0)
                    val made = create(w, h, dpi, surface)
                    display = made
                    number = made.display.displayId
                    return "OK $number"
                }
                SURFACE -> display?.surface = Surface.CREATOR.createFromParcel(data)
                TOUCH -> touch(data)
                KEY -> {
                    val now = SystemClock.uptimeMillis()
                    val key = data.readInt()
                    for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
                        send(KeyEvent(now, now, action, key, 0, 0, KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD))
                    }
                }
                STATE -> return "OK $sent|$error"
                STOP -> {
                    display?.release()
                    // After the answer has gone out.
                    Thread { Thread.sleep(300); exitProcess(0) }.start()
                }
            }
            return "OK"
        }

        /** Public, because Android keeps activities of other apps off private screens. */
        private fun create(w: Int, h: Int, dpi: Int, surface: Surface): VirtualDisplay {
            val system = object : ContextWrapper(null) {
                override fun getPackageName() = "android"
                override fun getOpPackageName() = "android"
            }
            val make = DisplayManager::class.java.getDeclaredConstructor(android.content.Context::class.java).apply { isAccessible = true }
            val flags = DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC or DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
            val touch = 1 shl 6 // VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH, not in the SDK
            val dm = make.newInstance(system)
            return runCatching { dm.createVirtualDisplay("Monke client", w, h, dpi, surface, flags or touch) }.getOrNull()
                ?: dm.createVirtualDisplay("Monke client", w, h, dpi, surface, flags)
                ?: error("Android did not make a screen")
        }

        private fun touch(data: Parcel) {
            val action = data.readInt()
            val count = data.readInt()
            val now = SystemClock.uptimeMillis()
            if (action == MotionEvent.ACTION_DOWN) downAt = now
            val ids = Array(count) { MotionEvent.PointerProperties() }
            val points = Array(count) { MotionEvent.PointerCoords() }
            for (i in 0 until count) {
                ids[i].id = data.readInt()
                ids[i].toolType = MotionEvent.TOOL_TYPE_FINGER
                points[i].x = data.readFloat()
                points[i].y = data.readFloat()
                points[i].pressure = 1f
                points[i].size = 1f
            }
            val e = MotionEvent.obtain(downAt, now, action, count, ids, points, 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0)
            send(e)
            e.recycle()
        }

        private fun send(event: InputEvent) {
            setDisplay.invoke(event, number)
            // 0 = do not wait for the app to handle it.
            if (inject.invoke(input, event, 0) == true) sent++ else error = "Android refused a touch"
        }
    }
}
