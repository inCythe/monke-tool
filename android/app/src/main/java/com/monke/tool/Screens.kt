package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Bitmap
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
internal data class ClientScreen(val number: Int, val w: Int, val h: Int, val seen: Area? = null) {
    /** The game without the clone's title bar; only this part is ever shown. */
    val game: Area get() = seen ?: ScreenHelper.gameOn(w, h)
}

/** Close enough to 16:9 to fill a picture; anything else would look squeezed. */
internal fun wide(w: Int, h: Int): Boolean = h > 0 && w * 9f / (h * 16f) in 0.95f..1.05f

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
    /** true = this app is foreground; null = task lookup unavailable. */
    val visible = mutableStateMapOf<String, Boolean?>()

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
        ask(binder, ScreenHelper.CAPTURE) { writeInt(if (inFront) 1 else 0) }
        hellos.clear()
        return true
    }

    /**
     * AppCloner draws its title bar 48 dp high, at the density of the phone's own
     * screen (seen as 80 pixels on a 640 x 360 screen, phone density 267).
     */
    private fun appClonerBar(app: Context): Int {
        val m = DisplayMetrics()
        @Suppress("DEPRECATION")
        app.getSystemService(DisplayManager::class.java).getDisplay(android.view.Display.DEFAULT_DISPLAY).getRealMetrics(m)
        return (48 * m.densityDpi + 80) / 160
    }

    /**
     * An Astral clone in its full screen leaves the status bar's strip and its
     * title bar, 34 dp at the density of its own screen, free at the top.
     */
    private fun astralBar(app: Context, dpi: Int): Int {
        @android.annotation.SuppressLint("InternalInsetResource", "DiscouragedApi")
        val id = app.resources.getIdentifier("status_bar_height", "dimen", "android")
        val strip = if (id == 0) 0 else app.resources.getDimensionPixelSize(id)
        return strip + Math.round(34 * dpi / 160f)
    }

    /** package -> what [Native.installedClients] says about its window. */
    @Volatile
    private var kinds = emptyMap<String, String>()
    /** package -> the strip its window was seen to leave free at the top, for its next screen. */
    private val gaps = java.util.concurrent.ConcurrentHashMap<String, Int>()

    private fun fill(app: Context, resize: Boolean) {
        val to = helper ?: error("no helper")
        val pkgs = Native.installedClients().split(',').filter { it.isNotBlank() }
        if (pkgs.isEmpty()) {
            Native.setScreens("off")
            return
        }
        val (w, h, dpi) = Native.screenSize().split('|').map { it.toInt() }
        kinds = pkgs.associate { it.substringBefore('=') to it.substringAfter('=') }
        var list = ""
        for (entry in pkgs) {
            val p = entry.substringBefore('=')
            val out = ask(to, ScreenHelper.MAKE) {
                writeString(p)
                writeInt(w)
                // Higher by what the clone puts above the game, which is cut off again.
                writeInt(h + when (kinds[p]) {
                    "1" -> appClonerBar(app)
                    "2" -> gaps[p] ?: astralBar(app, dpi)
                    else -> gaps[p] ?: 0
                })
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
            val old = all
            val changed = map != old.mapValues { it.value.copy(seen = null) }
            all = map.mapValues { (p, s) -> old[p]?.takeIf { it.copy(seen = null) == s } ?: s }
            // A new or resized screen starts without Monke's picture.
            if (changed) views.toMap().forEach { (p, v) -> output(p, v) }
        }
    }

    /** How often in a row a window was seen at the same place. */
    private val steady = HashMap<String, Int>()
    private var looks = 0

    /**
     * Asks the phone where the windows of these open clients are and shows only
     * that part, whatever made the clone. Every few seconds after a client was
     * opened, then once a minute. AppCloner's title bar is inside its window, so
     * there the window says nothing. Never on the main thread.
     */
    fun look(open: Set<String>) {
        val to = helper ?: return
        refreshVisibility()
        steady.keys.retainAll(open)
        val now = all
        val ask = open.filter { it in now && kinds[it].let { k -> k != null && k != "1" } }
        if (ask.isEmpty() || looks++ % 12 != 0 && ask.all { (steady[it] ?: 0) >= 3 }) return
        for (entry in Native.clientWindows().split(';')) {
            val p = entry.substringBefore('=')
            val s = now[p]?.takeIf { p in ask } ?: continue
            val (l, t, r, b) = entry.substringAfter('=').split(',').mapNotNull { it.toIntOrNull() }.takeIf { it.size == 4 } ?: continue
            val a = Area(l.coerceIn(0, s.w), t.coerceIn(0, s.h), r.coerceIn(0, s.w), b.coerceIn(0, s.h))
            // Something small, or moved out of the way, is not the game to look at.
            if (visible[p] != true || !stablePreviewArea(a, s.w, s.h, kinds[p] == "2")) continue
            if (a.w == s.w && a.bottom == s.h && a.top < s.h / 4) gaps[p] = a.top
            if (a == s.game) {
                steady[p] = (steady[p] ?: 0) + 1
                continue
            }
            steady[p] = 0
            val out = ask(to, ScreenHelper.AREA) {
                writeString(p)
                listOf(a.left, a.top, a.right, a.bottom).forEach { writeInt(it) }
            }
            if (out == "OK") main.post {
                // Unless it got another screen meanwhile.
                if (all[p] == s) all = all + (p to s.copy(seen = a))
            }
        }
    }

    fun refreshVisibility() {
        val to = helper ?: return
        val states = ask(to, ScreenHelper.VISIBLE)
        if (!states.startsWith("ERR")) {
            val next = states.split(';').mapNotNull { entry ->
                val p = entry.substringBefore('='); val v = entry.substringAfter('=').toIntOrNull() ?: return@mapNotNull null
                p to when (v) { 1 -> true; 0 -> false; else -> null }
            }.toMap()
            main.post { visible.keys.retainAll(next.keys); visible.putAll(next) }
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

    /** Batched helper sampling; no per-client su processes. */
    fun stats(packages: List<String>): String? {
        val to = helper ?: return null
        return ask(to, ScreenHelper.STATS) { writeStringList(packages.take(128)) }.takeUnless { it.startsWith("ERR") }
    }

    /** Actual running app PIDs from the existing system helper, independent of monitoring. */
    fun runningClients(): Map<String, Set<Int>>? {
        val to = helper ?: return null
        val answer = ask(to, ScreenHelper.RUNNING) { writeStringList(all.keys.take(128)) }
        if (!answer.startsWith("OK ")) return null
        return answer.removePrefix("OK ").split(';').mapNotNull { row ->
            val p = row.split('=', limit = 2)
            if (p.size != 2) null else p[0] to p[1].split(',').mapNotNull(String::toIntOrNull).filter { it > 0 }.toSet()
        }.toMap()
    }

    /** Stop card capture at its source without opening a live surface or changing render mode. */
    private val thumbnailPolicy = java.util.concurrent.ConcurrentHashMap<String, kotlin.Pair<IBinder, Boolean>>()
    fun thumbnails(pkg: String, enabled: Boolean) {
        val to = helper ?: return
        if (thumbnailPolicy.put(pkg, to to enabled) == (to to enabled)) return
        calls.execute { ask(to, ScreenHelper.THUMBNAILS) { writeString(pkg); writeInt(if (enabled) 1 else 0) } }
        if (!enabled) main.post { pictures.remove(pkg) }
    }

    // ---- pictures ---------------------------------------------------------

    /** Monke is on the phone's screen or not. Hidden, it takes no pictures. */
    fun front(on: Boolean) {
        inFront = on
        helper?.let { to -> calls.execute { ask(to, ScreenHelper.CAPTURE) { writeInt(if (on) 1 else 0) } } }
        RenderAdapter.front(on)
        views.toMap().forEach { (p, v) -> output(p, if (on) v else null) }
    }

    private fun show(pkg: String, surface: Surface) {
        views[pkg] = surface
        RenderAdapter.opened(pkg)
        output(pkg, surface)
    }

    /** Only if no other page took over the picture meanwhile. */
    private fun hide(pkg: String, surface: Surface) {
        if (views[pkg] !== surface) return
        views.remove(pkg)
        RenderAdapter.opened(views.keys.lastOrNull())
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
    var pictureWidth = 240

    fun refresh(pkgs: Set<String>) = synchronized(pairs) {
        val to = helper
        if (to == null) pairs.clear() else pairs.keys.retainAll(pkgs)
        val new = HashMap<String, ImageBitmap>()
        for (pkg in if (to == null) emptySet() else pkgs) {
            // A retained frame must not look like continued rendering.
            if (RenderAdapter.reduced[pkg] == true) { pairs.remove(pkg); continue }
            val old = pairs[pkg]
            var bytes: ByteArray? = null
            val out = ask(to!!, ScreenHelper.PICTURE, { bytes = it.createByteArray() }) {
                writeString(pkg)
                writeInt(old?.number ?: 0)
                writeInt(pictureWidth)
            }
            val (number, w, h) = out.removePrefix("OK ").split(' ').mapNotNull { it.toIntOrNull() }.takeIf { it.size == 3 } ?: continue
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

    fun key(pkg: String, code: Int) {
        val to = helper ?: return
        calls.execute { ask(to, ScreenHelper.KEY) { writeString(pkg); writeInt(code) } }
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
     * A client's screen, live and ready to use: the display is drawn straight
     * into a fixed-size SurfaceHolder. No live frame copy or bitmap allocation.
     */
    @android.annotation.SuppressLint("ClickableViewAccessibility")
    fun view(ctx: Context, pkg: String, screen: ClientScreen): android.view.SurfaceView {
        val view = android.view.SurfaceView(ctx)
        // SurfaceHolder owns a fixed-size producer buffer independently of the
        // Compose view's pixel size, including stop/resume and rotation.
        view.holder.setFixedSize(screen.w, screen.h)
        view.holder.addCallback(object : android.view.SurfaceHolder.Callback {
            override fun surfaceCreated(holder: android.view.SurfaceHolder) {
                show(pkg, holder.surface)
            }
            override fun surfaceChanged(holder: android.view.SurfaceHolder, format: Int, width: Int, height: Int) {
                if (width != screen.w || height != screen.h) holder.setFixedSize(screen.w, screen.h)
                else show(pkg, holder.surface)
            }
            override fun surfaceDestroyed(holder: android.view.SurfaceHolder) {
                hide(pkg, holder.surface)
            }
        })
        view.setOnTouchListener { v, e ->
            touch(pkg, e, v.width, v.height)
            true
        }
        return view
    }
}
