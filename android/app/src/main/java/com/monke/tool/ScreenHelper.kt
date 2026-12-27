package com.monke.tool

import android.annotation.SuppressLint
import android.content.ContextWrapper
import android.content.Intent
import android.graphics.PixelFormat
import android.graphics.SurfaceTexture
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.os.Binder
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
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
import java.util.concurrent.atomic.AtomicInteger
import kotlin.system.exitProcess

/**
 * Owns the clients' screens for [Screens] and passes touches on to them. Not
 * part of the app's process: a root shell starts it with `app_process`, and it
 * goes on as Android's system user. Screens owned by a normal app would not do:
 * Android 10 sends activities that Roblox opens itself back to the main screen.
 *
 * It outlives Monke's process, so the clients keep playing while Android
 * restarts Monke; meanwhile it calls out until Monke answers. Only Monke's own
 * user may talk to it.
 */
@SuppressLint("PrivateApi", "DiscouragedPrivateApi", "BlockedPrivateApi", "SoonBlockedPrivateApi")
internal object ScreenHelper {
    const val HELLO = "com.monke.tool.SCREEN_HELPER"

    /** Monke is here: its binder. Answers "OK build|screens". */
    const val ATTACH = 1
    /** package, width, height, density, 1 to change the size of one that exists. */
    const val MAKE = 2
    /** package, 1 and a surface, or 0: nobody looks at it. */
    const val SHOW = 3
    const val TOUCH = 4
    const val KEY = 5
    /** Answers "OK package=pictures since the last time,…|last error". */
    const val STATE = 6
    const val STOP = 7

    private const val NAME = "--nice-name=monke_screens"
    private const val SYSTEM = 1000
    private const val CALL_MS = 2_000L
    private const val GIVE_UP_MS = 12 * 3_600_000L

    /** args: root|run, the secret Monke knows it by, Monke's user id, Monke's build. */
    @JvmStatic
    fun main(args: Array<String>) {
        try {
            if (args[0] == "root") becomeSystem(args)
            Looper.prepareMainLooper()
            val remote = Remote(args[2].toInt(), args[3])
            Thread { callOut(remote, args[1]) }.start()
            println("ready as user ${Process.myUid()}")
            Looper.loop()
        } catch (e: Throwable) {
            println("helper: ${reason(e)}")
            exitProcess(1)
        }
    }

    /** Starts itself again as the system user, so Android never sees root behind the screens. */
    private fun becomeSystem(args: Array<String>) {
        Os.setgid(SYSTEM)
        Os.setuid(SYSTEM)
        val env = System.getenv().map { "${it.key}=${it.value}" }.toTypedArray()
        Os.execve(
            "/system/bin/app_process",
            arrayOf("app_process", "/system/bin", NAME, "com.monke.tool.ScreenHelper", "run", args[1], args[2], args[3]),
            env,
        )
    }

    /** Sends the binder until Monke answers, and again whenever Monke is gone. */
    private fun callOut(remote: Remote, secret: String) {
        var failed = 0
        while (true) {
            if (remote.alone) {
                try {
                    hello(remote, secret)
                    failed = 0
                } catch (e: Throwable) {
                    println("hello: ${reason(e)}")
                    if (++failed >= 5) exitProcess(1)
                }
                if (SystemClock.elapsedRealtime() - remote.aloneSince > GIVE_UP_MS) exitProcess(0)
            }
            Thread.sleep(CALL_MS)
        }
    }

    fun reason(e: Throwable): String {
        val cause = (e as? InvocationTargetException)?.targetException ?: e
        return "${cause.javaClass.simpleName}: ${cause.message.orEmpty()}".take(160)
    }

    /** The call's parameters differ by Android version. */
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

    /**
     * Takes the picture while nobody looks: Android puts a screen without one to
     * sleep, and the game with it.
     */
    private class Spare(w: Int, h: Int, handler: Handler, frames: AtomicInteger) {
        private val reader = runCatching {
            ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 3).apply {
                setOnImageAvailableListener({ r ->
                    runCatching { r.acquireLatestImage()?.close() }
                    frames.incrementAndGet()
                }, handler)
            }
        }.getOrNull()
        private val texture = if (reader == null) SurfaceTexture(false).apply { setDefaultBufferSize(w, h) } else null
        val surface: Surface = reader?.surface ?: Surface(texture)

        fun close() {
            reader?.close() ?: surface.release()
            texture?.release()
        }
    }

    private class Screen(val display: VirtualDisplay, var w: Int, var h: Int, var spare: Spare, val frames: AtomicInteger) {
        val number: Int = display.display.displayId
        var shown: Surface? = null
        var downAt = 0L
    }

    private class Remote(private val monke: Int, private val build: String) : Binder() {
        private val screens = sortedMapOf<String, Screen>()
        private var owner: IBinder? = null
        private var error = ""

        @Volatile
        var alone = true
            private set
        @Volatile
        var aloneSince = SystemClock.elapsedRealtime()
            private set

        private val handler = Handler(HandlerThread("pictures").apply { start() }.looper)
        private val input: Any
        private val inject: java.lang.reflect.Method
        private val setDisplay = InputEvent::class.java.getMethod("setDisplayId", Int::class.javaPrimitiveType)

        init {
            val type = Class.forName("android.hardware.input.InputManager")
            input = type.getMethod("getInstance").invoke(null)!!
            inject = type.getMethod("injectInputEvent", InputEvent::class.java, Int::class.javaPrimitiveType)
        }

        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            if (code !in ATTACH..STOP) return super.onTransact(code, data, reply, flags)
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
                ATTACH -> {
                    val monke = data.readStrongBinder()
                    monke.linkToDeath({ left(monke) }, 0)
                    owner = monke
                    alone = false
                    return "OK $build|${list()}"
                }
                MAKE -> {
                    val pkg = data.readString()!!
                    val (w, h, dpi) = List(3) { data.readInt() }
                    val resize = data.readInt() == 1
                    val old = screens[pkg]
                    if (old == null) {
                        val frames = AtomicInteger()
                        val spare = Spare(w, h, handler, frames)
                        screens[pkg] = Screen(create(w, h, dpi, spare.surface), w, h, spare, frames)
                    } else if (resize && (old.w != w || old.h != h)) {
                        val spare = Spare(w, h, handler, old.frames)
                        old.display.resize(w, h, dpi)
                        old.display.surface = spare.surface
                        old.shown = null
                        old.spare.close()
                        old.spare = spare
                        old.w = w
                        old.h = h
                    }
                    return "OK ${list()}"
                }
                SHOW -> {
                    val s = screen(data)
                    val surface = if (data.readInt() == 1) Surface.CREATOR.createFromParcel(data) else null
                    s.display.surface = surface ?: s.spare.surface
                    s.shown?.release()
                    s.shown = surface
                }
                TOUCH -> touch(screen(data), data)
                KEY -> {
                    val s = screen(data)
                    val now = SystemClock.uptimeMillis()
                    val key = data.readInt()
                    for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
                        send(s, KeyEvent(now, now, action, key, 0, 0, KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD))
                    }
                }
                STATE -> return "OK ${screens.entries.joinToString(",") { "${it.key}=${it.value.frames.getAndSet(0)}" }}|$error".also { error = "" }
                STOP -> {
                    screens.values.forEach { it.display.release() }
                    screens.clear()
                    // After the answer has gone out.
                    Thread { Thread.sleep(200); exitProcess(0) }.start()
                }
            }
            return "OK"
        }

        private fun screen(data: Parcel): Screen {
            val pkg = data.readString()
            return screens[pkg] ?: error("no screen for $pkg")
        }

        /** "package=number:WxH,…", the way `screens::set` reads it. */
        private fun list() = screens.entries.joinToString(",") { (p, s) -> "$p=${s.number}:${s.w}x${s.h}" }

        /** Monke's process ended: its pictures went with it, the clients stay. */
        private fun left(who: IBinder) = synchronized(this) {
            if (owner !== who) return@synchronized
            owner = null
            screens.values.forEach { s ->
                runCatching { s.display.surface = s.spare.surface }
                s.shown?.release()
                s.shown = null
            }
            aloneSince = SystemClock.elapsedRealtime()
            alone = true
        }

        /** Public, because Android keeps activities of other apps off private screens. */
        private fun create(w: Int, h: Int, dpi: Int, surface: Surface): VirtualDisplay {
            val system = object : ContextWrapper(null) {
                override fun getPackageName() = "android"
                override fun getOpPackageName() = "android"
            }
            val make = DisplayManager::class.java.getDeclaredConstructor(android.content.Context::class.java).apply { isAccessible = true }
            val dm = make.newInstance(system)
            val flags = DisplayManager.VIRTUAL_DISPLAY_FLAG_PUBLIC or DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
            // Not in the SDK: VIRTUAL_DISPLAY_FLAG_SUPPORTS_TOUCH, and
            // …_DESTROY_CONTENT_ON_REMOVAL: a client ends with its screen
            // instead of jumping to the phone's own one.
            val touch = 1 shl 6
            val destroy = 1 shl 8
            for (extra in listOf(touch or destroy, touch, 0)) {
                runCatching { dm.createVirtualDisplay("Monke client", w, h, dpi, surface, flags or extra) }
                    .onFailure { println("screen with flags $extra: ${reason(it)}") }
                    .getOrNull()?.let { return it }
            }
            error("Android did not make a screen")
        }

        private fun touch(s: Screen, data: Parcel) {
            val action = data.readInt()
            val count = data.readInt()
            val now = SystemClock.uptimeMillis()
            if (action == MotionEvent.ACTION_DOWN) s.downAt = now
            val ids = Array(count) { MotionEvent.PointerProperties() }
            val points = Array(count) { MotionEvent.PointerCoords() }
            for (i in 0 until count) {
                ids[i].id = data.readInt()
                ids[i].toolType = MotionEvent.TOOL_TYPE_FINGER
                // Sent as a share of the picture, whatever its size.
                points[i].x = data.readFloat() * s.w
                points[i].y = data.readFloat() * s.h
                points[i].pressure = 1f
                points[i].size = 1f
            }
            val e = MotionEvent.obtain(s.downAt, now, action, count, ids, points, 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0)
            send(s, e)
            e.recycle()
        }

        private fun send(s: Screen, event: InputEvent) {
            setDisplay.invoke(event, s.number)
            // 0 = do not wait for the app to handle it.
            if (inject.invoke(input, event, 0) != true) error = "Android refused a touch"
        }
    }
}
