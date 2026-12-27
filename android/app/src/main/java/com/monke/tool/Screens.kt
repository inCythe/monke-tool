package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.SurfaceTexture
import android.os.Binder
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.Process
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.TextureView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** A client's own screen. */
internal data class ClientScreen(val number: Int, val w: Int, val h: Int)

/**
 * Every client runs on a screen of its own, and Monke shows those screens as
 * pictures. [ScreenHelper] owns them; this is Monke's end of the line.
 */
internal object Screens {
    private const val KEY_SECRET = "screen_secret"

    /** package -> screen. Empty while there is no helper. */
    var all by mutableStateOf<Map<String, ClientScreen>>(emptyMap())
        private set
    /** Why there are no screens; "" when all is well. */
    var problem by mutableStateOf("")
        private set
    /** Pictures per second of each client. */
    var fps by mutableStateOf<Map<String, Int>>(emptyMap())
        private set

    private class View(val surface: Surface)

    private val main = Handler(Looper.getMainLooper())
    private val me = Binder()
    private val calls = Executors.newSingleThreadExecutor()
    private val repairs = Executors.newSingleThreadExecutor()
    private val hellos = LinkedBlockingQueue<IBinder>()
    private val frames = ConcurrentHashMap<String, AtomicInteger>()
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
    private val views = HashMap<String, View>()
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
        val said = runCatching { connect(app); fill(resize) }.exceptionOrNull()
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
        helper = binder
        hellos.clear()
        return true
    }

    private fun fill(resize: Boolean) {
        val to = helper ?: error("no helper")
        val pkgs = Native.installedClients().split(',').filter { it.isNotBlank() }
        if (pkgs.isEmpty()) {
            Native.setScreens("off")
            return
        }
        val (w, h, dpi) = Native.screenSize().split('|').map { it.toInt() }
        var list = ""
        for (p in pkgs) {
            val out = ask(to, ScreenHelper.MAKE) {
                writeString(p)
                writeInt(w)
                writeInt(h)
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
            if (changed) views.toMap().forEach { (p, v) -> output(p, v.surface) }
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

    private fun ask(to: IBinder, code: Int, fill: Parcel.() -> Unit = {}): String {
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        return try {
            data.fill()
            if (to.transact(code, data, reply, 0)) reply.readString() ?: "ERR no answer" else "ERR the helper refused"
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
        views.toMap().forEach { (p, v) -> output(p, if (on) v.surface else null) }
    }

    private fun show(pkg: String, surface: Surface) {
        views[pkg] = View(surface)
        output(pkg, surface)
    }

    /** Only if no other page took over the picture meanwhile. */
    private fun hide(pkg: String, surface: Surface) {
        if (views[pkg]?.surface !== surface) return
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

    /** Once a second while Monke is on the screen. */
    fun count(seconds: Float) {
        val to = helper ?: return
        val out = ask(to, ScreenHelper.STATE)
        if (!out.startsWith("OK ")) return
        val hidden = out.removePrefix("OK ").substringBefore('|').split(',').mapNotNull { e ->
            val (p, n) = e.split('=').takeIf { it.size == 2 } ?: return@mapNotNull null
            p to (n.toIntOrNull() ?: 0)
        }.toMap()
        val sum = hidden.mapValues { (p, n) -> ((n + (frames[p]?.getAndSet(0) ?: 0)) / seconds + 0.5f).toInt() }
        main.post { fps = sum }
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

    fun back(pkg: String) {
        val to = helper ?: return
        calls.execute {
            ask(to, ScreenHelper.KEY) {
                writeString(pkg)
                writeInt(KeyEvent.KEYCODE_BACK)
            }
        }
    }

    /** Shows a client's screen; with [touch] it can be used as well. */
    fun view(ctx: Context, pkg: String, screen: ClientScreen, touch: Boolean): TextureView {
        val view = TextureView(ctx)
        val counter = frames.getOrPut(pkg) { AtomicInteger() }
        var out: Surface? = null
        view.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
                texture.setDefaultBufferSize(screen.w, screen.h)
                out = Surface(texture).also { show(pkg, it) }
            }

            override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
                // TextureView sets the buffer to the view's size.
                texture.setDefaultBufferSize(screen.w, screen.h)
            }

            override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
                out?.let {
                    hide(pkg, it)
                    it.release()
                }
                out = null
                return true
            }

            override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {
                counter.incrementAndGet()
            }
        }
        if (touch) {
            @android.annotation.SuppressLint("ClickableViewAccessibility")
            view.setOnTouchListener { v, e ->
                touch(pkg, e, v.width, v.height)
                true
            }
        }
        return view
    }
}
