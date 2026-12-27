package com.monke.tool

import android.content.Context
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Native.load()
        OrientationOverlay.applyFromConfig(this)
        Thread { runCatching { Native.ensureDisplay() } }.apply { isDaemon = true }.start()
        // Monitoring was left on but the process was killed and nothing
        // restarted the service: pick it back up without resetting clients.
        MonkeService.resume(this)
        // And start it by itself when asked to, if it is not running yet.
        val startOnOpen = runCatching {
            org.json.JSONObject(Native.configJson()).optBoolean("start_on_open", false)
        }.getOrDefault(false)
        if (startOnOpen && !MonkeService.wantRunning(this)) MonkeService.start(this)
        setContent { MonkeTheme { App() } }
    }

    override fun onResume() {
        super.onResume()
        // Re-apply after returning from the overlay permission screen.
        OrientationOverlay.applyFromConfig(this)
    }

    override fun onStart() {
        super.onStart()
        shown = true
        Screens.front(true)
    }

    override fun onStop() {
        shown = false
        Screens.front(false)
        super.onStop()
    }

    companion object {
        /** Someone can see Monke. */
        @Volatile
        var shown = false
            private set
    }
}

internal enum class Tab(val label: String, val icon: Ico) {
    Clients("Clients", Ico.Grid),
    Activity("Activity", Ico.Activity),
    Settings("Settings", Ico.Settings),
}

internal data class Notice(val text: String, val error: Boolean, val id: Long = SystemClock.elapsedRealtime())

/**
 * UI state, refreshed by the polling loops in [App]. One per process, so an
 * action goes on when the activity is made anew. JNI calls can reach a
 * root shell, so every call here runs on Dispatchers.IO and only the result
 * is published to Compose state.
 */
internal class AppModel private constructor(private val ctx: Context, val scope: CoroutineScope) {
    companion object {
        /** Key in [pending] of an action on every client. */
        const val ALL = "*"
        private var one: AppModel? = null

        @Synchronized
        fun get(ctx: Context): AppModel =
            one ?: AppModel(ctx.applicationContext, MainScope()).also { one = it }
    }

    /** Clients nobody is signed in to. */
    var others by mutableStateOf<List<Client>>(emptyList())
    val clients: List<Client> get() = clientsOf(accounts, others)
    /** What the last scan found, set up or not. */
    var found by mutableStateOf<List<Acc>>(emptyList())
    var scanning by mutableStateOf(false)

    var stat by mutableStateOf(Stat())
    var accounts by mutableStateOf<List<Acc>>(emptyList())
    var logs by mutableStateOf<List<LogLine>>(emptyList())
    var live by mutableStateOf(LiveTel())
    var execCheck by mutableStateOf(true)
    /** How often the card pictures are asked for, 0 = never. */
    var cardRefreshMs by mutableStateOf(1000L)
    /** Width the card pictures are scaled to. */
    var cardPicturePx by mutableStateOf(360)
    /** Frame rate asked of the opened client's display. */
    var liveFps by mutableStateOf(30)
    var showPictures by mutableStateOf(true)
    var showBar by mutableStateOf(true)
    var dimClosed by mutableStateOf(true)
    /** Frames per second each client draws, as measured from its pictures. */
    var fps by mutableStateOf<Map<String, Int>>(emptyMap())
    var timerBases by mutableStateOf<Map<String, TimerBase>>(emptyMap())
    var now by mutableLongStateOf(SystemClock.elapsedRealtime())

    var overlayOk by mutableStateOf(true)
    var rootMsg by mutableStateOf("")
    var lastError by mutableStateOf("")

    /** Target state while Start/Stop is in flight (null when settled). */
    var transition by mutableStateOf<Boolean?>(null)
    private var transitionAt = 0L

    /** package -> action currently running for that client. */
    val pending = mutableStateMapOf<String, String>()
    var notice by mutableStateOf<Notice?>(null)

    val running: Boolean get() = transition ?: stat.running
    val rootOk: Boolean get() = rootMsg.isEmpty() || rootMsg.startsWith("root via")

    fun toast(text: String, error: Boolean = false) {
        notice = Notice(text, error)
    }

    fun toggleMonitoring() {
        if (transition != null) return
        val target = !stat.running
        transition = target
        transitionAt = SystemClock.elapsedRealtime()
        lastError = ""
        if (!(if (target) MonkeService.start(ctx) else MonkeService.stop(ctx))) {
            transition = null
            toast("Android did not let Monke ${if (target) "start" else "stop"} monitoring. Open Monke and try again.", error = true)
        }
    }

    /** Main thread, after every poll. */
    private fun publish(s: Stat, a: List<Acc>, o: List<Client>, err: String) {
        val t = SystemClock.elapsedRealtime()
        stat = s
        accounts = a
        others = o
        timerBases = nextTimerBases(timerBases, a, t)
        now = t
        lastError = err
        val target = transition ?: return
        val age = t - transitionAt
        val refused = target && err.isNotEmpty() && age > 1500
        if (s.running == target || refused || age > 30_000) transition = null
    }

    /** This build, as Android knows it. */
    private val self = ctx.packageManager.getPackageInfo(ctx.packageName, 0)
    val versionName: String = self.versionName ?: "?"
    @Suppress("DEPRECATION")
    val versionCode = self.versionCode

    /** Every published version, newest first. */
    var versions by mutableStateOf<List<Version>>(emptyList())
    /** What the update line says; [updateBusy] while checking or installing. */
    var updateText by mutableStateOf("")
    var updateBusy by mutableStateOf(false)

    fun checkVersions() {
        if (updateBusy) return
        updateBusy = true
        updateText = "Checking…"
        scope.launch {
            val out = withContext(Dispatchers.IO) { runCatching { Native.versions() }.getOrElse { "ERR ${it.message}" } }
            val list = readVersions(out)
            updateBusy = false
            if (list.isNotEmpty()) versions = list
            val new = list.firstOrNull()?.takeIf { it.code > versionCode }
            updateText = when {
                list.isEmpty() -> "Could not check: ${out.removePrefix("ERR ")}"
                new != null -> "Version ${new.name} is ready, ${new.mb} MB"
                else -> "This is the newest version"
            }
        }
    }

    fun install(v: Version) {
        if (updateBusy) return
        updateBusy = true
        updateText = "Downloading ${v.name}…"
        val work = scope.launch(Dispatchers.IO) {
            val err = runCatching { Native.installVersion(v.code, ctx.filesDir.path) }.getOrElse { it.message ?: "failed" }
            withContext(Dispatchers.Main) {
                updateBusy = false
                updateText = if (err.isEmpty()) "Installed. Monke opens again in a moment." else "${v.name} was not installed: $err"
            }
        }
        scope.launch {
            while (work.isActive) {
                delay(400)
                if (!updateBusy) break
                val p = runCatching { Native.updateProgress() }.getOrDefault(0)
                updateText = if (p >= 100) "Installing ${v.name}. Monke closes and opens again." else "Downloading ${v.name}, $p%"
            }
        }
    }

    fun scan() {
        if (scanning) return
        scanning = true
        scope.launch(Dispatchers.IO) {
            val list = readFound()
            withContext(Dispatchers.Main) {
                found = list
                scanning = false
                val known = accounts.map { it.pkg }.toSet()
                if (list.isEmpty()) toast("No signed-in Roblox client found. Sign in to one, then scan again.", error = true)
                else if (list.all { it.pkg in known }) toast("Every signed-in client is already set up")
            }
        }
    }

    fun retryScreens() {
        scope.launch(Dispatchers.IO) { runCatching { Screens.ensure(ctx, again = true) } }
    }

    /** Run one action off the main thread; [key] (the client) shows a spinner meanwhile. */
    private fun run(key: String, action: String, call: () -> String, done: (String) -> Unit) {
        if (pending.containsKey(key)) return
        pending[key] = action
        scope.launch(Dispatchers.IO) {
            // A client that opens now needs its screen first.
            runCatching { Screens.ensure(ctx) }
            val err = runCatching(call).getOrElse { it.message ?: "failed" }
            val a = readAccounts()
            val o = readOthers()
            withContext(Dispatchers.Main) {
                pending.remove(key)
                accounts = a
                others = o
                done(err)
            }
        }
    }

    fun act(pkg: String, name: String, action: String, call: () -> String) = run(pkg, action, call) { err ->
        if (err.isNotBlank()) toast("$action, $name: $err", error = true)
    }

    fun actAll(action: String, call: () -> String) = run(ALL, action, call) { err ->
        if (err.isNotBlank()) toast("$action: $err", error = true)
    }

    /** Main 1 s poll: status, accounts, logs, timers. */
    suspend fun pollOnce(tick: Int) {
        if (tick % 10 == 0) runCatching { Native.syncAccounts() }
        val s = readStat()
        val a = readAccounts()
        val o = readOthers()
        val l = readLogs()
        val cfg = runCatching { org.json.JSONObject(Native.configJson()) }.getOrNull()
        val ec = cfg?.optBoolean("exec_check", true) ?: true
        val err = MonkeService.lastError(ctx)
        withContext(Dispatchers.Main) {
            logs = l
            execCheck = ec
            cardRefreshMs = cfg?.optLong("card_refresh_ms", 1000L)?.coerceIn(0L, 60_000L) ?: 1000L
            cardPicturePx = cfg?.optInt("card_picture_px", 360)?.coerceIn(160, 640) ?: 360
            liveFps = cfg?.optInt("live_fps", 30)?.coerceIn(1, 60) ?: 30
            showPictures = cfg?.optBoolean("show_card_pictures", true) ?: true
            showBar = cfg?.optBoolean("show_countdown_bar", true) ?: true
            dimClosed = cfg?.optBoolean("dim_closed_cards", true) ?: true
            Screens.pictureWidth = cardPicturePx
            Screens.liveFps = liveFps
            publish(s, a, o, err)
        }
    }

    suspend fun pollPermissions() {
        val o = runCatching { android.provider.Settings.canDrawOverlays(ctx) }.getOrDefault(false)
        val r = runCatching { Native.rootStatus() }.getOrDefault("")
        withContext(Dispatchers.Main) {
            overlayOk = o
            rootMsg = r
        }
    }

    fun retryRoot() {
        scope.launch(Dispatchers.IO) {
            val r = runCatching { Native.reprobeRoot() }.getOrDefault("")
            withContext(Dispatchers.Main) {
                rootMsg = r
                if (r.startsWith("root via")) toast("Root granted ($r)") else toast("Still no root", error = true)
            }
        }
    }
}

@Composable
private fun App() {
    val ctx = LocalContext.current
    val model = remember { AppModel.get(ctx) }
    var tab by remember { mutableStateOf(Tab.Clients) }
    var opened by remember { mutableStateOf<String?>(null) }
    var navCollapsed by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            var tick = 0
            while (true) {
                // The engine works without this; it is only for whoever looks.
                if (MainActivity.shown || model.transition != null) model.pollOnce(tick++)
                delay(1_000)
            }
        }
    }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                // Each reading starts a root shell: only while someone looks.
                if (MainActivity.shown) {
                    val lt = readLiveTel()
                    withContext(Dispatchers.Main) { model.live = lt }
                }
                delay(3_000)
            }
        }
    }
    LaunchedEffect(model.rootOk) {
        // Clients that are open already show up as soon as Monke does.
        if (model.rootOk) withContext(Dispatchers.IO) { runCatching { Screens.ensure(ctx) } }
    }
    LaunchedEffect(tab) {
        if (tab == Tab.Clients) withContext(Dispatchers.IO) {
            while (true) {
                // The dark page behind an opened client needs no new pictures.
                val every = model.cardRefreshMs
                if (every > 0 && MainActivity.shown && opened == null) {
                    val live = model.clients.filter { it.open && !it.outside }
                    Screens.refresh(live.map { it.pkg }.toSet())
                    withContext(Dispatchers.Main) { model.fps = live.associate { it.pkg to Screens.fpsOf(it.pkg) } }
                    delay(every)
                } else {
                    delay(500)
                }
            }
        }
    }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                if (MainActivity.shown) model.pollPermissions()
                delay(3_000)
            }
        }
    }
    // So countdowns go on between engine polls.
    LaunchedEffect(Unit) {
        while (true) {
            delay(1_000)
            if (MainActivity.shown) model.now = SystemClock.elapsedRealtime()
        }
    }

    BoxWithConstraints(Modifier.fillMaxSize().background(Ground)) {
        val wc = widthClassOf(maxWidth)
        val short = maxHeight < 600.dp
        // The full sidebar needs about 450 dp.
        val low = maxHeight < 480.dp
        CompositionLocalProvider(LocalWidthClass provides wc, LocalShort provides short) {
            val page: @Composable () -> Unit = {
                when (tab) {
                    Tab.Clients -> ClientsPage(model) { opened = it }
                    Tab.Settings -> SettingsPage(model)
                    Tab.Activity -> ActivityPage(model)
                }
            }
            when (wc) {
                WidthClass.Compact -> Column(Modifier.fillMaxSize()) {
                    TopBar(model)
                    PageFrame(Modifier.weight(1f), page)
                    BottomNav(tab) { tab = it }
                }
                WidthClass.Medium -> Row(Modifier.fillMaxSize()) {
                    Sidebar(model, tab, collapsed = true, canCollapse = false, onToggle = {}) { tab = it }
                    PageFrame(Modifier.weight(1f), page)
                }
                WidthClass.Expanded -> Row(Modifier.fillMaxSize()) {
                    Sidebar(model, tab, collapsed = navCollapsed || low, canCollapse = !low, onToggle = { navCollapsed = it }) { tab = it }
                    PageFrame(Modifier.weight(1f), page)
                }
            }
            model.clients.find { it.pkg == opened }?.let { ClientPreview(model, it, maxWidth, maxHeight, { p -> opened = p }) { opened = null } }
            NoticeHost(model, Modifier.align(Alignment.BottomCenter).padding(bottom = if (wc == WidthClass.Compact) 72.dp else 20.dp))
        }
    }
}

/** Content area: side padding by width class, capped width on huge screens. */
@Composable
private fun PageFrame(modifier: Modifier, content: @Composable () -> Unit) {
    val wc = LocalWidthClass.current
    val short = LocalShort.current
    val h = 12.dp
    val v = if (short) 10.dp else 16.dp
    Box(modifier.fillMaxHeight(), contentAlignment = Alignment.TopCenter) {
        Box(Modifier.widthIn(max = 1180.dp).fillMaxSize().padding(start = h, end = h, top = v)) {
            content()
        }
    }
}

@Composable
private fun StatusLine(model: AppModel) {
    val running = model.running
    val label = when {
        model.transition == true -> "Starting…"
        model.transition == false -> "Stopping…"
        running -> "Monitoring ${fmtSession(model.stat.uptimeSecs)}"
        else -> "Monitoring is off"
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Dot(if (model.transition != null) Info else if (running) Ok else Fg3)
        Spacer(Modifier.width(8.dp))
        FitText(label, Fg2, META)
    }
}

@Composable
private fun TopBar(model: AppModel) {
    val label = when {
        model.transition == true -> "Starting…"
        model.transition == false -> "Stopping…"
        model.running -> "Monitoring ${fmtSession(model.stat.uptimeSecs)}"
        else -> "Off"
    }
    Row(
        Modifier.fillMaxWidth().background(Surface1).padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(20.dp)
        Spacer(Modifier.width(8.dp))
        Text("Monke Tool", color = Fg, fontSize = BODY, fontFamily = Display, fontWeight = FontWeight.Bold)
        Spacer(Modifier.weight(1f))
        Dot(if (model.transition != null) Info else if (model.running) Ok else Fg3, 7.dp)
        Spacer(Modifier.width(6.dp))
        Text(label, color = Fg3, fontSize = MICRO, maxLines = 1)
    }
    Divider()
}

@Composable
private fun BottomNav(selected: Tab, onSelect: (Tab) -> Unit) {
    Column(Modifier.fillMaxWidth().background(Surface1)) {
        Divider()
        Row(Modifier.fillMaxWidth().height(56.dp), verticalAlignment = Alignment.CenterVertically) {
            Tab.entries.forEach { t ->
                val on = t == selected
                Column(
                    Modifier.weight(1f).fillMaxHeight().clickable(role = Role.Tab) { onSelect(t) },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Box(
                        Modifier.clip(RoundedCornerShape(12.dp)).background(if (on) Surface3 else Surface1)
                            .padding(horizontal = 16.dp, vertical = 4.dp),
                    ) {
                        Icon(t.icon, if (on) Accent else Fg3, 20.dp)
                    }
                    Spacer(Modifier.height(3.dp))
                    Text(t.label, color = if (on) Fg else Fg3, fontSize = MICRO, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal)
                }
            }
        }
    }
}

@Composable
private fun Sidebar(
    model: AppModel,
    selected: Tab,
    collapsed: Boolean,
    canCollapse: Boolean,
    onToggle: (Boolean) -> Unit,
    onSelect: (Tab) -> Unit,
) {
    Column(
        Modifier.width(if (collapsed) 58.dp else 200.dp).fillMaxHeight().background(Surface1).animateContentSize()
            .padding(horizontal = if (collapsed) 10.dp else 12.dp, vertical = 14.dp),
        horizontalAlignment = if (collapsed) Alignment.CenterHorizontally else Alignment.Start,
    ) {
        if (collapsed) {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { Mark(30.dp) }
        } else {
            Box(Modifier.padding(horizontal = 6.dp, vertical = 2.dp)) { Brand() }
        }
        Spacer(Modifier.height(18.dp))
        Tab.entries.forEach { t ->
            val on = t == selected
            Row(
                Modifier.fillMaxWidth().height(38.dp).clip(RoundedCornerShape(RADIUS_SM))
                    .background(if (on) Surface3 else Surface1)
                    .clickable(role = Role.Tab) { onSelect(t) }
                    .semantics { if (collapsed) contentDescription = t.label }
                    .padding(horizontal = if (collapsed) 0.dp else 10.dp),
                horizontalArrangement = if (collapsed) Arrangement.Center else Arrangement.Start,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(t.icon, if (on) Accent else Fg3, 18.dp)
                if (!collapsed) {
                    Spacer(Modifier.width(11.dp))
                    FitText(t.label, if (on) Fg else Fg2, BODY, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal)
                }
            }
            Spacer(Modifier.height(4.dp))
        }
        Spacer(Modifier.weight(1f))
        if (collapsed) {
            Dot(if (model.transition != null) Info else if (model.running) Ok else Fg3, 9.dp)
            Spacer(Modifier.height(10.dp))
        } else {
            Box(Modifier.padding(horizontal = 10.dp)) { StatusLine(model) }
            Spacer(Modifier.height(10.dp))
        }
        if (canCollapse) {
            Box(
                Modifier.fillMaxWidth().height(34.dp).clip(RoundedCornerShape(RADIUS_SM)).background(Surface2)
                    .clickable(role = Role.Button) { onToggle(!collapsed) }
                    .semantics { contentDescription = if (collapsed) "Show menu labels" else "Hide menu labels" },
                contentAlignment = Alignment.Center,
            ) {
                Icon(Ico.Panel, Fg2, 17.dp)
            }
        }
    }
}

@Composable
private fun NoticeHost(model: AppModel, modifier: Modifier) {
    val n = model.notice
    LaunchedEffect(n?.id) {
        if (n != null) {
            delay(if (n.error) 6_000 else 3_500)
            if (model.notice?.id == n.id) model.notice = null
        }
    }
    AnimatedVisibility(
        visible = n != null,
        modifier = modifier,
        enter = fadeIn() + slideInVertically { it / 2 },
        exit = fadeOut() + slideOutVertically { it / 2 },
    ) {
        val shown = n ?: return@AnimatedVisibility
        val color = if (shown.error) Err else Ok
        Row(
            Modifier.padding(horizontal = 16.dp).widthIn(max = 560.dp).clip(RoundedCornerShape(RADIUS_SM))
                .background(Surface3).border(1.dp, color.copy(alpha = 0.4f), RoundedCornerShape(RADIUS_SM))
                .clickable { model.notice = null }.padding(horizontal = 14.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (shown.error) Ico.Alert else Ico.Check, color, 16.dp)
            Spacer(Modifier.width(10.dp))
            Text(shown.text, color = Fg, fontSize = META)
        }
    }
}
