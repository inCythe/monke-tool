package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Bitmap
import android.graphics.SurfaceTexture
import android.hardware.display.DisplayManager
import android.os.Binder
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.Process
import android.os.SystemClock
import android.util.DisplayMetrics
import android.view.MotionEvent
import android.view.Surface
import android.view.TextureView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.content.ContextCompat
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/** A client's own screen. */
internal data class ClientScreen(val number: Int, val w: Int, val h: Int) {
    /** Height of the clone's own title bar at the top, which is never shown. */
    val bar: Int get() = ScreenHelper.bar(w, h)
}

/**
 * Every client runs on a screen of its own. The cards show a small picture of it
 * about once a second, an opened client is shown live: several live pictures at
 * once are more than these phones draw smoothly beside the games. [ScreenHelper] owns them; this is Monke's end of the line.
 */
internal object Screens {
    private const val KEY_SECRET = "screen_secret"

    /** package -> screen. Empty while there is no helper. */
    var all by mutableStateOf<Map<String, ClientScreen>>(emptyMap())
        private set
    /** Why there are no screens; "" when all is well. */
    var problem by mutableStateOf("")
        private set
    /** The last small picture of each client. */
    val pictures = mutableStateMapOf<String, ImageBitmap>()

    private val main = Handler(Looper.getMainLooper())
    private val me = Binder()
    private val calls = Executors.newSingleThreadExecutor()
    private val repairs = Executors.newSingleThreadExecutor()
    private val hellos = LinkedBlockingQueue<IBinder>()
    /** Set once, with the ear for the helper's calls. */
    @android.annotation.SuppressLint("StaticFieldLeak")
    private var home: Context? = null
    @Volatile
    private var secret = ""
    @Volatile
    private var helper: IBinder? = null
    private var failedAt = 0L
    private var lostAt = 0L

    /** What is on Monke's pages. Main thread. */
    private val views = HashMap<String, Surface>()
    @Volatile
    private var inFront = false

    /**
     * Makes sure every client has a screen; blocks for as long as that takes, so
     * never on the main thread. [resize] also gives existing screens the size
     * from the settings, for when their clients are about to be closed anyway.
     * After a failure it rests for a minute, unless asked [again].
     * Without screens clients open on the phone's own one, so this only reports.
     */
    @Synchronized
    fun ensure(ctx: Context, resize: Boolean = false, again: Boolean = false) {
        if (!Native.load()) return
        val app = ctx.applicationContext
        listen(app)
        if (helper == null && !resize && !again && failedAt > 0 && SystemClock.elapsedRealtime() - failedAt < 60_000) return
        val said = runCatching { connect(app); fill(app, resize) }.exceptionOrNull()
        if (said == null) {
            failedAt = 0
            main.post { problem = "" }
            return
        }
        failedAt = SystemClock.elapsedRealtime()
        val why = said.message ?: said.javaClass.simpleName
        Native.setScreens("off")
        Native.note("clients can't run inside Monke, they open on the phone's own screen: $why", true)
        main.post {
            all = emptyMap()
            problem = why
        }
    }

    private fun listen(app: Context) {
        if (home != null) return
        home = app
        secret = app.getSharedPreferences(MonkeService.PREFS, Context.MODE_PRIVATE).getString(KEY_SECRET, "").orEmpty()
        val ear = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                val x = intent.extras ?: return
                if (secret.isNotEmpty() && x.getString("secret") == secret) x.getBinder("binder")?.let { hellos.offer(it) }
            }
        }
        val thread = HandlerThread("screens").apply { start() }
        // Exported, since the helper is another user; the secret tells it from others.
        ContextCompat.registerReceiver(app, ear, IntentFilter(ScreenHelper.HELLO), null, Handler(thread.looper), ContextCompat.RECEIVER_EXPORTED)
    }

    private fun connect(app: Context) {
        if (helper?.isBinderAlive == true) return
        helper = null
        @Suppress("DEPRECATION")
        val build = app.packageManager.getPackageInfo(app.packageName, 0).versionCode
        // One from before Monke's process was restarted calls every 2 s.
        if (secret.isNotEmpty()) hellos.poll(3_500, TimeUnit.MILLISECONDS)?.let { if (attach(it, build)) return }
        secret = UUID.randomUUID().toString().replace("-", "")
        hellos.clear()
        // Saved at once: Android may end this process at any moment.
        app.getSharedPreferences(MonkeService.PREFS, Context.MODE_PRIVATE).edit().putString(KEY_SECRET, secret).commit()
        val refused = Native.screenHelper(app.packageCodePath, secret, Process.myUid(), build)
        if (refused.isNotEmpty()) error(refused)
        val binder = hellos.poll(25, TimeUnit.SECONDS)
            ?: error("the helper did not answer. ${Native.screenHelperWords().ifBlank { "It left no message." }}")
        if (!attach(binder, build)) error("the helper stopped again")
    }

    /** False when it is another version's, which is stopped then, or gone. */
    private fun attach(binder: IBinder, build: Int): Boolean {
        val out = ask(binder, ScreenHelper.ATTACH) { writeStrongBinder(me) }
        if (!out.startsWith("OK ")) return false
        if (out.removePrefix("OK ").substringBefore('|') != build.toString()) {
            ask(binder, ScreenHelper.STOP)
            return false
        }
        if (runCatching { binder.linkToDeath({ repairs.execute { lost(binder) } }, 0) }.isFailure) return false
        synchronized(pairs) { pairs.clear() }
        helper = binder
        hellos.clear()
        return true
    }

    /**
     * AppCloner draws its title bar 48 dp high, at the density of the phone's own
     * screen (seen as 80 pixels on a 640 x 360 screen, phone density 267).
     */
    private fun titleBar(app: Context): Int {
        val m = DisplayMetrics()
        @Suppress("DEPRECATION")
        app.getSystemService(DisplayManager::class.java).getDisplay(android.view.Display.DEFAULT_DISPLAY).getRealMetrics(m)
        return (48 * m.densityDpi + 80) / 160
    }

    private fun fill(app: Context, resize: Boolean) {
        val to = helper ?: error("no helper")
        val pkgs = Native.installedClients().split(',').filter { it.isNotBlank() }
        if (pkgs.isEmpty()) {
            Native.setScreens("off")
            return
        }
        val (w, h, dpi) = Native.screenSize().split('|').map { it.toInt() }
        val bar = titleBar(app)
        var list = ""
        for (p in pkgs) {
            val out = ask(to, ScreenHelper.MAKE) {
                writeString(p)
                writeInt(w)
                // The plain Roblox app has no title bar.
                writeInt(if (p == "com.roblox.client") h else h + bar)
                writeInt(dpi)
                writeInt(if (resize) 1 else 0)
            }
            if (!out.startsWith("OK ")) error("no screen for $p: ${out.removePrefix("ERR ")}")
            list = out.removePrefix("OK ")
        }
        Native.setScreens(list)
        val map = list.split(',').mapNotNull { e ->
            val m = ENTRY.matchEntire(e) ?: return@mapNotNull null
            val (p, n, sw, sh) = m.destructured
            p to ClientScreen(n.toInt(), sw.toInt(), sh.toInt())
        }.toMap()
        main.post {
            val changed = map != all
            all = map
            // A new or resized screen starts without Monke's picture.
            if (changed) views.toMap().forEach { (p, v) -> output(p, v) }
        }
    }

    private val ENTRY = Regex("(.+)=(\\d+):(\\d+)x(\\d+)")

    /** The helper's process ended, and the screens and clients with it. */
    private fun lost(who: IBinder) {
        if (helper !== who) return
        helper = null
        val now = SystemClock.elapsedRealtime()
        val again = lostAt > 0 && now - lostAt < 300_000
        lostAt = now
        Native.setScreens(if (again) "off" else "")
        Native.note(if (again) "the clients' screens went away twice in 5 minutes" else "the clients' screens went away, making new ones", true)
        main.post {
            all = emptyMap()
            if (again) problem = "the clients' screens went away twice in 5 minutes. Stop and start monitoring to try again."
        }
        if (!again) home?.let { ensure(it) }
    }

    private fun ask(to: IBinder, code: Int, read: (Parcel) -> Unit = {}, fill: Parcel.() -> Unit = {}): String {
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        return try {
            data.fill()
            if (to.transact(code, data, reply, 0)) (reply.readString() ?: "ERR no answer").also { read(reply) } else "ERR the helper refused"
        } catch (e: Exception) {
            "ERR the helper is gone"
        } finally {
            data.recycle()
            reply.recycle()
        }
    }

    // ---- pictures ---------------------------------------------------------

    /** Monke is on the phone's screen or not. Hidden, it takes no pictures. */
    fun front(on: Boolean) {
        inFront = on
        views.toMap().forEach { (p, v) -> output(p, if (on) v else null) }
    }

    private fun show(pkg: String, surface: Surface) {
        views[pkg] = surface
        output(pkg, surface)
    }

    /** Only if no other page took over the picture meanwhile. */
    private fun hide(pkg: String, surface: Surface) {
        if (views[pkg] !== surface) return
        views.remove(pkg)
        output(pkg, null)
    }

    private fun output(pkg: String, surface: Surface?) {
        val to = helper ?: return
        if (pkg !in all) return
        val take = surface?.takeIf { it.isValid && inFront }
        ask(to, ScreenHelper.SHOW) {
            writeString(pkg)
            writeInt(if (take != null) 1 else 0)
            take?.writeToParcel(this, 0)
        }
    }

    /** Two bitmaps in turn, so the one on the screen is never written to. */
    private class Pair(val w: Int, val h: Int) {
        private val both = List(2) { Bitmap.createBitmap(w, h, Bitmap.Config.RGB_565) }
        private var turn = 0
        var number = 0

        fun write(bytes: ByteArray, number: Int): ImageBitmap {
            turn = 1 - turn
            this.number = number
            both[turn].copyPixelsFromBuffer(ByteBuffer.wrap(bytes))
            return both[turn].asImageBitmap()
        }
    }

    private val pairs = HashMap<String, Pair>()

    /** New pictures of these clients, off the main thread; the others' are dropped. */
    /** Width the card pictures are scaled to, set from the settings. */
    @Volatile
    var pictureWidth = 360

    /** Frame rate the opened client asks the display for, from the settings. */
    @Volatile
    var liveFps = 30

    /** Frames per second a client is drawing, measured from the helper's frame numbers. */
    private class Rate(var number: Int, var at: Long, var fps: Int = 0)
    private val rates = HashMap<String, Rate>()

    fun fpsOf(pkg: String): Int = synchronized(rates) { rates[pkg]?.fps ?: 0 }

    fun refresh(pkgs: Set<String>) = synchronized(pairs) {
        val to = helper
        if (to == null) pairs.clear() else pairs.keys.retainAll(pkgs)
        val new = HashMap<String, ImageBitmap>()
        for (pkg in if (to == null) emptySet() else pkgs) {
            val old = pairs[pkg]
            var bytes: ByteArray? = null
            val out = ask(to!!, ScreenHelper.PICTURE, { bytes = it.createByteArray() }) {
                writeString(pkg)
                writeInt(old?.number ?: 0)
                writeInt(pictureWidth)
            }
            val (number, w, h) = out.removePrefix("OK ").split(' ').mapNotNull { it.toIntOrNull() }.takeIf { it.size == 3 } ?: continue
            synchronized(rates) {
                val now = System.currentTimeMillis()
                val last = rates[pkg]
                if (last == null || now - last.at < 300) {
                    if (last == null) rates[pkg] = Rate(number, now)
                } else {
                    last.fps = (((number - last.number).coerceAtLeast(0)) * 1000f / (now - last.at)).toInt()
                    last.number = number
                    last.at = now
                }
            }
            val data = bytes?.takeIf { it.size == w * h * 2 } ?: continue
            val pair = old?.takeIf { it.w == w && it.h == h } ?: Pair(w, h).also { pairs[pkg] = it }
            new[pkg] = pair.write(data, number)
        }
        val keep = pairs.keys.toSet()
        // All at once, so the page is drawn anew only once.
        main.post {
            pictures.keys.retainAll(keep)
            pictures.putAll(new)
        }
        Unit
    }

    private fun touch(pkg: String, e: MotionEvent, width: Int, height: Int) {
        val to = helper ?: return
        if (width <= 0 || height <= 0) return
        val action = e.action
        val ids = IntArray(e.pointerCount) { e.getPointerId(it) }
        val at = FloatArray(e.pointerCount * 2) { i -> if (i % 2 == 0) e.getX(i / 2) / width else e.getY(i / 2) / height }
        calls.execute {
            ask(to, ScreenHelper.TOUCH) {
                writeString(pkg)
                writeInt(action)
                writeInt(ids.size)
                ids.forEachIndexed { i, id ->
                    writeInt(id)
                    writeFloat(at[i * 2])
                    writeFloat(at[i * 2 + 1])
                }
            }
        }
    }

    /**
     * A client's screen, live and ready to use. Frames come through an
     * ImageReader, so the asked frame rate is a real cap: a frame that arrives
     * too early is dropped instead of being drawn.
     */
    @android.annotation.SuppressLint("ClickableViewAccessibility")
    fun view(ctx: Context, pkg: String, screen: ClientScreen): android.view.View {
        val view = android.widget.ImageView(ctx)
        view.scaleType = android.widget.ImageView.ScaleType.FIT_XY
        view.setBackgroundColor(android.graphics.Color.BLACK)
        val reader = android.media.ImageReader.newInstance(
            screen.w, screen.h, android.graphics.PixelFormat.RGBA_8888, 2,
        )
        var last = 0L
        // Two buffers and a bitmap kept across frames, so a capped stream does
        // not allocate a megabyte a frame and stutter on the collector.
        var padded = ByteArray(0)
        var pixels = ByteArray(0)
        // Three bitmaps in rotation: the view may still be drawing the last one
        // when the next arrives, and writing a bitmap being drawn is a native
        // crash.
        val pool = arrayOfNulls<Bitmap>(3)
        var slot = 0
        // Conversion runs on its own thread; only the swap to the view is on main.
        val worker = HandlerThread("monke-frame").apply { start() }
        val frames = Handler(worker.looper)
        reader.setOnImageAvailableListener({ r ->
            val img = runCatching { r.acquireLatestImage() }.getOrNull() ?: return@setOnImageAvailableListener
            val now = SystemClock.elapsedRealtime()
            val gap = 1000L / liveFps.coerceIn(1, 60)
            if (now - last < gap) { runCatching { img.close() }; return@setOnImageAvailableListener }
            last = now
            try {
                val plane = img.planes[0]
                val w = img.width
                val h = img.height
                if (padded.size != plane.rowStride * h) padded = ByteArray(plane.rowStride * h)
                if (pixels.size != w * 4 * h) pixels = ByteArray(w * 4 * h)
                plane.buffer.rewind()
                plane.buffer.get(padded)
                for (y in 0 until h) System.arraycopy(padded, y * plane.rowStride, pixels, y * w * 4, w * 4)
            } finally {
                runCatching { img.close() }
            }
            frames.post {
                val w = screen.w
                val h = screen.h
                slot = (slot + 1) % pool.size
                val bmp = pool[slot]?.takeIf { it.width == w && it.height == h }
                    ?: Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).also { pool[slot] = it }
                runCatching { bmp.copyPixelsFromBuffer(ByteBuffer.wrap(pixels)) }
                main.post {
                    if (view.isAttachedToWindow) view.setImageBitmap(bmp)
                }
            }
        }, frames)
        view.addOnAttachStateChangeListener(object : android.view.View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: android.view.View) { show(pkg, reader.surface) }
            override fun onViewDetachedFromWindow(v: android.view.View) {
                hide(pkg, reader.surface)
                worker.quitSafely()
                runCatching { reader.close() }
            }
        })
        view.setOnTouchListener { v, e ->
            touch(pkg, e, v.width, v.height)
            true
        }
        return view
    }
}
