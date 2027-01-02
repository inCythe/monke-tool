package com.monke.tool

import android.annotation.SuppressLint
import android.content.ContextWrapper
import android.content.Intent
import android.graphics.PixelFormat
import android.graphics.SurfaceTexture
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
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
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import java.lang.reflect.InvocationTargetException
import kotlin.system.exitProcess

/** A part of a client's screen, in its pixels. */
internal data class Area(val left: Int, val top: Int, val right: Int, val bottom: Int) {
    val w: Int get() = right - left
    val h: Int get() = bottom - top
}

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
    /** package, left, top, right, bottom: the part of the screen that is the game. */
    const val AREA = 5
    /** package, number of the picture Monke has. Answers "OK number width height" and
     *  the picture as RGB 565, or "same". */
    const val PICTURE = 6
    const val STOP = 7
    const val STATS = 8
    const val KEY = 9
    const val VISIBLE = 10
    const val CAPTURE = 11
    const val THUMBNAILS = 12
    const val RUNNING = 13

    private const val NAME = "--nice-name=monke_screens"
    private const val SYSTEM = 1000
    private const val CALL_MS = 2_000L
    private const val GIVE_UP_MS = 12 * 3_600_000L

    /** The game's part, unless the phone says otherwise: whatever a screen is higher
     *  than 16:9 is the clone's title bar. */
    fun gameOn(w: Int, h: Int) = Area(0, (h - w * 9 / 16).coerceAtLeast(0), w, h)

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
        // READPROC supplementary group lets the system helper read client metrics.
        runCatching { Os::class.java.getMethod("setgroups", IntArray::class.java).invoke(null, intArrayOf(SYSTEM, 3009)) }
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

    /** A small copy of a picture. */
    private class Small(val number: Int, val w: Int, val h: Int, val bytes: ByteArray)

    /**
     * Takes the pictures while the client is not open large: Android puts a screen
     * without a surface to sleep, and the game with it. Keeps the newest one, for
     * the cards.
     */
    private class Spare(w: Int, h: Int, handler: Handler) {
        private var newest: Image? = null
        private var number = 0
        private var closed = false
        private var sampling = true
        private var rowBuffer = ByteArray(0)

        private val reader = runCatching {
            ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 2).apply {
                setOnImageAvailableListener({ r ->
                    synchronized(this@Spare) {
                        // Free the held image first so acquireLatest has both slots.
                        newest?.close()
                        newest = null
                        val image = if (closed) null else runCatching { r.acquireLatestImage() }.getOrNull()
                        if (image != null) {
                            if (sampling) { newest = image; number = numbers.incrementAndGet() } else image.close()
                        }
                    }
                }, handler)
            }
        }.getOrNull()
        private val texture = if (reader == null) SurfaceTexture(false).apply { setDefaultBufferSize(w, h) } else null
        val surface: Surface = reader?.surface ?: Surface(texture)

        /** Null when there is none yet, or none newer than [seen]. */
        fun small(seen: Int, want: Int, game: Area?): Small? = synchronized(this) {
            val image = newest?.takeIf { number != seen } ?: return@synchronized null
            val plane = image.planes[0]
            val from = plane.buffer
            val part = game?.takeIf { it.right <= image.width && it.bottom <= image.height } ?: gameOn(image.width, image.height)
            val step = ((part.w + want - 1) / want).coerceAtLeast(1)
            val w = part.w / step
            val h = part.h / step
            val need = w * step * 4
            if (rowBuffer.size != need) rowBuffer = ByteArray(need)
            val row = rowBuffer
            val out = ByteArray(w * h * 2)
            var o = 0
            for (y in 0 until h) {
                from.position((part.top + y * step + step / 2) * plane.rowStride + part.left * 4)
                from.get(row)
                var i = 0
                repeat(w) {
                    var r = 0
                    var g = 0
                    var b = 0
                    repeat(step) {
                        r += row[i].toInt() and 255
                        g += row[i + 1].toInt() and 255
                        b += row[i + 2].toInt() and 255
                        i += 4
                    }
                    val p = (r / step shr 3 shl 11) or (g / step shr 2 shl 5) or (b / step shr 3)
                    out[o++] = p.toByte()
                    out[o++] = (p shr 8).toByte()
                }
            }
            Small(number, w, h, out)
        }

        fun close() = synchronized(this) {
            closed = true
            newest?.close()
            newest = null
            reader?.close() ?: surface.release()
            texture?.release()
        }

        fun sampling(enabled: Boolean) = synchronized(this) {
            sampling = enabled
            if (!enabled) { newest?.close(); newest = null }
        }

        companion object {
            /** Counts across all screens, so no number ever means two pictures. */
            private val numbers = java.util.concurrent.atomic.AtomicInteger()
        }
    }

    private class Screen(val display: VirtualDisplay, var w: Int, var h: Int, @Volatile var spare: Spare) {
        val number: Int = display.display.displayId
        var shown: Surface? = null
        var thumbnails = true
        var visible: Boolean? = null
        var downAt = 0L
        @Volatile
        var game: Area? = null
    }

    private class Remote(private val monke: Int, private val build: String) : Binder() {
        private val stats = RootStats()
        private val focus by lazy { DisplayFocus() }
        private val screens = sortedMapOf<String, Screen>()
        private var owner: IBinder? = null
        private var capturing = false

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
            java.util.concurrent.Executors.newSingleThreadScheduledExecutor().scheduleWithFixedDelay({
                // No extra task work while no screen has been created.
                val active = synchronized(this) { screens.isNotEmpty() && capturing && !alone }
                if (active) {
                    val top = runCatching { focus.packages() }.getOrNull()
                    synchronized(this) {
                        for ((pkg, s) in screens) {
                            val visible = top?.get(s.number)?.let { it == pkg }
                            if (s.visible != visible) {
                                s.visible = visible
                                runCatching { route(s) }
                            }
                        }
                    }
                }
            }, 0, 300, java.util.concurrent.TimeUnit.MILLISECONDS)
            val type = Class.forName("android.hardware.input.InputManager")
            input = type.getMethod("getInstance").invoke(null)!!
            inject = type.getMethod("injectInputEvent", InputEvent::class.java, Int::class.javaPrimitiveType)
        }

        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            if (code !in ATTACH..CAPTURE) return super.onTransact(code, data, reply, flags)
            if (getCallingUid() != monke) return false
            // What follows is the helper's own doing, not Monke's.
            val caller = clearCallingIdentity()
            var small: Small? = null
            val answer = try {
                if (code == STATS) {
                    stats.sample(data.createStringArrayList().orEmpty())
                } else if (code == PICTURE) {
                    // Copying takes a few milliseconds; touches don't wait for it.
                    val s = synchronized(this) { screen(data) }
                    small = s.spare.small(data.readInt(), data.readInt().coerceIn(160, 640), s.game)
                    small?.let { "OK ${it.number} ${it.w} ${it.h}" } ?: "same"
                } else {
                    synchronized(this) { handle(code, data) }
                }
            } catch (e: Throwable) {
                "ERR ${reason(e)}"
            } finally {
                restoreCallingIdentity(caller)
            }
            reply?.writeString(answer)
            small?.let { reply?.writeByteArray(it.bytes) }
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
                        val spare = Spare(w, h, handler)
                        screens[pkg] = Screen(create(w, h, dpi, spare.surface), w, h, spare).also { route(it) }
                    } else if (resize && (old.w != w || old.h != h)) {
                        val spare = Spare(w, h, handler)
                        old.display.resize(w, h, dpi)
                        old.display.surface = spare.surface
                        old.shown = null
                        old.spare.close()
                        old.spare = spare
                        old.game = null
                        old.w = w
                        old.h = h
                        route(old)
                    }
                    return "OK ${list()}"
                }
                SHOW -> {
                    val pkg = data.readString()!!
                    val s = screens[pkg] ?: error("no client screen")
                    val surface = if (data.readInt() == 1) Surface.CREATOR.createFromParcel(data) else null
                    val previous = s.shown
                    s.shown = surface
                    route(s)
                    previous?.release()
                    if (surface != null) runCatching { focus.fitOwnedClient(pkg, s.number, s.w, s.h) }
                }
                TOUCH -> touch(screen(data), data)
                KEY -> {
                    val s = screen(data)
                    val key = data.readInt()
                    require(key == KeyEvent.KEYCODE_BACK)
                    val now = SystemClock.uptimeMillis()
                    for (action in intArrayOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
                        val event = KeyEvent(now, SystemClock.uptimeMillis(), action, key, 0, 0, android.view.KeyCharacterMap.VIRTUAL_KEYBOARD, 0,
                            KeyEvent.FLAG_FROM_SYSTEM or KeyEvent.FLAG_VIRTUAL_HARD_KEY, InputDevice.SOURCE_KEYBOARD)
                        send(s, event)
                    }
                }
                CAPTURE -> {
                    capturing = data.readInt() == 1
                    screens.values.forEach { route(it) }
                }
                VISIBLE -> return screens.entries.joinToString(";") { (p, s) -> "$p=${when (s.visible) { true -> 1; false -> 0; null -> -1 }}" }
                RUNNING -> return "OK ${stats.running(data.createStringArrayList().orEmpty())}"
                THUMBNAILS -> {
                    val s = screen(data)
                    s.thumbnails = data.readInt() == 1
                    route(s)
                }
                AREA -> screen(data).game = List(4) { data.readInt() }.let { (l, t, r, b) -> Area(l, t, r, b) }
                STOP -> {
                    screens.values.forEach { it.display.release() }
                    screens.clear()
                    // After the answer has gone out.
                    Thread { Thread.sleep(200); exitProcess(0) }.start()
                }
            }
            return "OK"
        }

        private fun route(s: Screen) {
            s.display.surface = if (capturing && s.visible == true) s.shown ?: s.spare.surface else s.spare.surface
            s.spare.sampling(capturing && s.thumbnails && s.shown == null && s.visible == true)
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
            capturing = false
            screens.values.forEach { s ->
                runCatching { s.display.surface = s.spare.surface }
                s.spare.sampling(false)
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
            check(inject.invoke(input, event, 0) == true) { "Android refused the touch" }
        }
    }
}
