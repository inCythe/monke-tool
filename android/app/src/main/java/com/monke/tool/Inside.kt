package com.monke.tool

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.PixelFormat
import android.graphics.SurfaceTexture
import android.media.ImageReader
import android.os.Binder
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Parcel
import android.os.Process
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * Test: one client on a screen of its own, shown on a page of Monke instead of
 * floating. [InsideHelper] owns the screen. While the page is closed the picture
 * goes to [spare], because Android puts a screen without a picture to sleep, and
 * the game with it.
 */
internal object Inside {
    const val WIDTH = 1280
    const val HEIGHT = 720
    private const val DPI = 213

    /** Null while nothing runs inside Monke. */
    var client by mutableStateOf<Client?>(null)
        private set
    var showing by mutableStateOf(false)
    var busy by mutableStateOf("")
        private set
    var problem by mutableStateOf("")
        private set
    /** What came of the last test, shown in Settings. */
    var result by mutableStateOf("")
        private set

    var display by mutableStateOf(-1)
        private set
    /** Screens the client is on: its own is [display], the main one is 0. */
    var screens by mutableStateOf("")
        private set
    var fps by mutableStateOf(0)
        private set
    var black by mutableStateOf(false)
    var touches by mutableStateOf("")
        private set
    var othersOpen by mutableStateOf(0)
        private set
    /** Whether Android says it can put apps on extra screens. */
    var supported by mutableStateOf(true)
        private set

    private val frames = AtomicInteger()
    private var remote: IBinder? = null
    private var spare: ImageReader? = null
    private var watch: Job? = null
    private var shown: Surface? = null
    private val me = Binder()
    private val calls = Executors.newSingleThreadExecutor()

    fun open(ctx: Context, model: AppModel, c: Client) {
        if (client != null || busy.isNotEmpty()) return
        val app = ctx.applicationContext
        client = c
        problem = ""
        result = ""
        screens = ""
        touches = ""
        fps = 0
        black = false
        showing = true
        supported = app.packageManager.hasSystemFeature(PackageManager.FEATURE_ACTIVITIES_ON_SECONDARY_DISPLAYS)
        busy = "Starting the helper…"
        model.scope.launch {
            val failed = withContext(Dispatchers.IO) { runCatching { start(app, c) }.getOrElse { it.message ?: "failed" } }
            busy = ""
            if (failed.isNotEmpty()) problem = failed
            watch = model.scope.launch { watch(model) }
        }
    }

    /** "" or what went wrong. */
    private suspend fun start(app: Context, c: Client): String {
        val helper = connect(app).getOrElse { return it.message.orEmpty() }
        val thread = HandlerThread("inside").apply { start() }
        val sink = ImageReader.newInstance(WIDTH, HEIGHT, PixelFormat.RGBA_8888, 3)
        sink.setOnImageAvailableListener({ r ->
            runCatching { r.acquireLatestImage()?.close() }
            frames.incrementAndGet()
        }, Handler(thread.looper))
        spare = sink
        val made = ask(helper, InsideHelper.START) {
            writeInt(WIDTH)
            writeInt(HEIGHT)
            writeInt(DPI)
            sink.surface.writeToParcel(this, 0)
            writeStrongBinder(me)
        }
        val number = made.removePrefix("OK ").toIntOrNull() ?: return "No extra screen: ${made.removePrefix("ERR ")}"
        withContext(Dispatchers.Main) {
            remote = helper
            display = number
            busy = "Opening Roblox…"
            shown?.let { output(it) }
        }
        return heard(Native.insideOpen(c.pkg, number))
    }

    private suspend fun connect(app: Context): Result<IBinder> {
        val secret = UUID.randomUUID().toString().replace("-", "")
        val found = CompletableDeferred<IBinder>()
        val ear = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                val x = intent.extras ?: return
                if (x.getString("secret") == secret) x.getBinder("binder")?.let { found.complete(it) }
            }
        }
        // Exported, since the helper is another user; the secret tells it from others.
        ContextCompat.registerReceiver(app, ear, IntentFilter(InsideHelper.HELLO), ContextCompat.RECEIVER_EXPORTED)
        try {
            val out = Native.insideHelper(app.packageCodePath, secret, Process.myUid())
            if (out.startsWith("ERR")) return Result.failure(Exception(out.removePrefix("ERR ")))
            val binder = withTimeoutOrNull(25_000) { found.await() }
            if (binder != null) return Result.success(binder)
            val said = Native.insideLook(client?.pkg.orEmpty()).substringAfter('|', "")
            return Result.failure(Exception("The helper did not answer. ${said.ifBlank { "It left no message." }}"))
        } finally {
            runCatching { app.unregisterReceiver(ear) }
        }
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

    /** Takes "OK screens|error"; returns the problem, if any. */
    private suspend fun heard(out: String): String {
        if (out.startsWith("ERR")) return out.removePrefix("ERR ")
        val (on, said) = out.removePrefix("OK ").split('|', limit = 2).let { it[0].trim() to it.getOrElse(1) { "" }.trim() }
        withContext(Dispatchers.Main) { screens = on }
        return said
    }

    private suspend fun watch(model: AppModel) {
        var round = 0
        while (client != null) {
            delay(1_000)
            fps = frames.getAndSet(0)
            val helper = remote ?: continue
            val state = withContext(Dispatchers.IO) { ask(helper, InsideHelper.STATE) }
            touches = if (state.startsWith("OK ")) {
                val (n, error) = state.removePrefix("OK ").split('|', limit = 2)
                if (error.isEmpty()) "$n sent" else "$n sent, $error"
            } else {
                state.removePrefix("ERR ")
            }
            if (++round % 4 == 0 && busy.isEmpty()) {
                val c = client ?: break
                val out = withContext(Dispatchers.IO) { runCatching { Native.insideLook(c.pkg) }.getOrDefault("") }
                if (out.startsWith("OK ")) screens = out.removePrefix("OK ").substringBefore('|').trim()
                othersOpen = model.clients.count { it.pkg != c.pkg && it.open }
            }
        }
    }

    /** Where the picture goes; null = the page is closed. Main thread. */
    fun show(surface: Surface?) {
        shown = surface
        output(surface ?: spare?.surface ?: return)
    }

    private fun output(surface: Surface) {
        ask(remote ?: return, InsideHelper.SURFACE) { surface.writeToParcel(this, 0) }
    }

    fun frame() {
        frames.incrementAndGet()
    }

    fun touch(e: MotionEvent, width: Int, height: Int) {
        val helper = remote ?: return
        if (width <= 0 || height <= 0) return
        val action = e.action
        val ids = IntArray(e.pointerCount) { e.getPointerId(it) }
        val at = FloatArray(e.pointerCount * 2) { i ->
            if (i % 2 == 0) e.getX(i / 2) * WIDTH / width else e.getY(i / 2) * HEIGHT / height
        }
        calls.execute {
            ask(helper, InsideHelper.TOUCH) {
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

    fun back() {
        val helper = remote ?: return
        calls.execute { ask(helper, InsideHelper.KEY) { writeInt(KeyEvent.KEYCODE_BACK) } }
    }

    fun join(model: AppModel) {
        val c = client ?: return
        if (busy.isNotEmpty() || display < 0) return
        busy = "Joining the game…"
        problem = ""
        model.scope.launch {
            val failed = withContext(Dispatchers.IO) { runCatching { heard(Native.insideJoin(c.pkg, display)) }.getOrElse { it.message ?: "failed" } }
            busy = ""
            problem = failed
        }
    }

    fun close(model: AppModel) {
        val c = client ?: return
        if (busy.isNotEmpty()) return
        busy = "Closing…"
        problem = ""
        model.scope.launch {
            // Without a screen there was nothing opened on it.
            val out = if (display < 0) "OK |" else withContext(Dispatchers.IO) { runCatching { Native.insideClose(c.pkg, display) }.getOrElse { "ERR ${it.message}" } }
            busy = ""
            if (out.startsWith("ERR")) {
                // The screen stays: without it the client would jump to the main one.
                problem = "Not closed: ${out.removePrefix("ERR ")}"
                return@launch
            }
            val (before, after) = out.removePrefix("OK ").split('|', limit = 2)
            result = when {
                before.isEmpty() -> ""
                before == "0" -> "Client ${c.letter} closed. No other client was open."
                before == after -> "Client ${c.letter} closed. The $after other open clients stayed open."
                else -> "Client ${c.letter} closed. Of $before other open clients, $after stayed open."
            }
            end()
        }
    }

    private suspend fun end() {
        val helper = remote
        remote = null
        withContext(Dispatchers.IO) { helper?.let { ask(it, InsideHelper.STOP) } }
        watch?.cancel()
        spare?.close()
        spare = null
        display = -1
        client = null
        showing = false
    }
}

/** The page: the client's screen, and next to it what works. */
@Composable
internal fun InsidePage(model: AppModel) {
    val c = Inside.client ?: return
    BackHandler { Inside.showing = false }
    Row(Modifier.fillMaxSize().padding(8.dp)) {
        Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.Center) {
            Box(Modifier.aspectRatio(Inside.WIDTH.toFloat() / Inside.HEIGHT).background(Color.Black), contentAlignment = Alignment.Center) {
                AndroidView(::screenView, Modifier.fillMaxSize())
                if (Inside.busy.isNotEmpty()) {
                    Row(Modifier.background(Surface2).padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Spinner(Fg2)
                        Spacer(Modifier.width(10.dp))
                        Text(Inside.busy, color = Fg, fontSize = BODY)
                    }
                }
            }
        }
        Spacer(Modifier.width(8.dp))
        Column(Modifier.width(164.dp).fillMaxHeight().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text("Client ${c.letter}", color = Fg, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
            Text(c.name, color = Fg3, fontSize = META)
            Checks()
            if (Inside.problem.isNotEmpty()) Text(Inside.problem, color = Err, fontSize = MICRO)
            val free = Inside.busy.isEmpty()
            val wide = Modifier.fillMaxWidth()
            GhostButton("Join the game", Ico.Play, enabled = free && c.user != null && Inside.display >= 0, modifier = wide) { Inside.join(model) }
            GhostButton("Back key", Ico.Rotate, enabled = Inside.display >= 0, modifier = wide) { Inside.back() }
            GhostButton("Leave it running", Ico.Home, modifier = wide) { Inside.showing = false }
            GhostButton("Close client", Ico.X, color = Err, enabled = free, modifier = wide) { Inside.close(model) }
        }
    }
}

@Composable
private fun Checks() {
    val own = Inside.display.toString()
    val on = Inside.screens
    Check("Extra screens", if (Inside.supported) "allowed" else "not announced by Android", Inside.supported)
    Check(
        "Client is on",
        when {
            on.isEmpty() -> "no screen yet"
            on == own -> "its own screen"
            on == "0" -> "the main screen"
            else -> "both screens"
        },
        if (on.isEmpty()) null else on == own,
    )
    Check("Picture", if (Inside.fps == 0) "nothing new" else if (Inside.black) "black, ${Inside.fps} fps" else "${Inside.fps} fps", Inside.fps > 0 && !Inside.black)
    Check("Touches", Inside.touches.ifEmpty { "not ready" }, if (Inside.touches.isEmpty()) null else Inside.touches.endsWith("sent"))
    Check("Other clients open", "${Inside.othersOpen}", null)
}

@Composable
private fun Check(name: String, value: String, ok: Boolean?) {
    Column {
        Text(name, color = Fg3, fontSize = MICRO)
        StateLabel(value, when (ok) { true -> Ok; false -> Err; null -> Fg3 })
    }
}

/** Shows the extra screen and sends touches back. */
private fun screenView(ctx: Context): TextureView {
    val view = TextureView(ctx)
    var out: Surface? = null
    view.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
        override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
            texture.setDefaultBufferSize(Inside.WIDTH, Inside.HEIGHT)
            out = Surface(texture).also { Inside.show(it) }
        }

        override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
            // TextureView sets the buffer to the view's size.
            texture.setDefaultBufferSize(Inside.WIDTH, Inside.HEIGHT)
        }

        override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
            Inside.show(null)
            out?.release()
            out = null
            return true
        }

        override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Inside.frame()
    }
    @android.annotation.SuppressLint("ClickableViewAccessibility")
    view.setOnTouchListener { v, e ->
        Inside.touch(e, v.width, v.height)
        true
    }
    // A small copy is enough to tell a black picture.
    view.post(object : Runnable {
        override fun run() {
            if (view.isAttachedToWindow && view.isAvailable) {
                view.getBitmap(32, 18)?.let { b ->
                    val pixels = IntArray(32 * 18)
                    b.getPixels(pixels, 0, 32, 0, 0, 32, 18)
                    b.recycle()
                    Inside.black = pixels.all { p -> (p shr 16 and 255) + (p shr 8 and 255) + (p and 255) < 24 }
                }
            }
            if (Inside.showing) view.postDelayed(this, 2_000)
        }
    })
    return view
}

/** Settings → Inside Monke. */
@Composable
internal fun InsideSettings(model: AppModel) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val running = Inside.client
    ListCard {
        Column {
            if (running != null) {
                SettingRow("Client ${running.letter} runs inside Monke", running.name) {
                    Row {
                        GhostButton("Show", Ico.Phone) { Inside.showing = true }
                        Spacer(Modifier.width(8.dp))
                        GhostButton("Close", Ico.X, color = Err, busy = Inside.busy.isNotEmpty()) { Inside.close(model) }
                    }
                }
            } else {
                model.clients.forEachIndexed { i, c ->
                    if (i > 0) Divider()
                    SettingRow("Client ${c.letter}", c.name) {
                        GhostButton("Open inside", Ico.Phone, enabled = !model.running) { Inside.open(ctx, model, c) }
                    }
                }
            }
        }
    }
    Spacer(Modifier.height(10.dp))
    if (Inside.result.isNotEmpty()) {
        Text(Inside.result, color = Fg, fontSize = META)
        Spacer(Modifier.height(6.dp))
    }
    Text(
        if (model.running) "Stop monitoring first: it would restart the client."
        else "A test with one client. It opens on a screen of its own, shown on a page here instead of as a floating window.",
        color = if (model.running) Warn else Fg3, fontSize = MICRO,
    )
}
