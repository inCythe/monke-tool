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
import androidx.compose.ui.text.style.TextOverflow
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
        val ec = runCatching {
            org.json.JSONObject(Native.configJson()).optBoolean("exec_check", true)
        }.getOrDefault(true)
        val err = MonkeService.lastError(ctx)
        withContext(Dispatchers.Main) {
            logs = l
            execCheck = ec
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
    var large by remember { mutableStateOf<String?>(null) }
    var navCollapsed by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            var tick = 0
            while (true) {
                model.pollOnce(tick++)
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
                delay(500)
            }
        }
    }
    LaunchedEffect(model.rootOk) {
        // Clients that are open already show up as soon as Monke does.
        if (model.rootOk) withContext(Dispatchers.IO) { runCatching { Screens.ensure(ctx) } }
    }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            var last = SystemClock.elapsedRealtime()
            while (true) {
                delay(1_000)
                val t = SystemClock.elapsedRealtime()
                if (MainActivity.shown) Screens.count((t - last) / 1000f)
                last = t
            }
        }
    }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                model.pollPermissions()
                delay(2_000)
            }
        }
    }
    // Local 250 ms clock so countdowns run smoothly between engine polls.
    LaunchedEffect(Unit) {
        while (true) {
            delay(250)
            model.now = SystemClock.elapsedRealtime()
        }
    }

    BoxWithConstraints(Modifier.fillMaxSize().background(Ground)) {
        val wc = widthClassOf(maxWidth)
        val short = maxHeight < 600.dp
        CompositionLocalProvider(LocalWidthClass provides wc, LocalShort provides short) {
            val page: @Composable () -> Unit = {
                when (tab) {
                    Tab.Clients -> ClientsPage(model) { large = it }
                    Tab.Settings -> SettingsPage(model)
                    Tab.Activity -> ActivityPage(model)
                }
            }
            val one = model.clients.find { it.pkg == large }
            if (one != null) ClientPage(model, one, { large = it }) { large = null } else when (wc) {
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
                    Sidebar(model, tab, collapsed = navCollapsed, canCollapse = true, onToggle = { navCollapsed = it }) { tab = it }
                    PageFrame(Modifier.weight(1f), page)
                }
            }
            NoticeHost(model, Modifier.align(Alignment.BottomCenter).padding(bottom = if (wc == WidthClass.Compact) 72.dp else 20.dp))
        }
    }
}

/** Content area: side padding by width class, capped width on huge screens. */
@Composable
private fun PageFrame(modifier: Modifier, content: @Composable () -> Unit) {
    val wc = LocalWidthClass.current
    val short = LocalShort.current
    val h = if (wc == WidthClass.Compact) 12.dp else 18.dp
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
        Text(label, color = Fg2, fontSize = META, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun TopBar(model: AppModel) {
    Row(
        Modifier.fillMaxWidth().background(Surface1).padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Brand(compact = true)
        Spacer(Modifier.weight(1f))
        StatusLine(model)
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
    val width = if (collapsed) 64.dp else 200.dp
    Row(Modifier.fillMaxHeight()) {
        Column(
            Modifier.width(width).fillMaxHeight().background(Surface1).animateContentSize()
                .padding(horizontal = if (collapsed) 10.dp else 12.dp, vertical = 14.dp),
        ) {
            if (collapsed) {
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Box(Modifier.size(30.dp).background(Accent, RoundedCornerShape(9.dp)), contentAlignment = Alignment.Center) {
                        Text("M", color = OnAccent, fontFamily = Display, fontWeight = FontWeight.Bold)
                    }
                }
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
                        Text(t.label, color = if (on) Fg else Fg2, fontSize = BODY, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1)
                    }
                }
                Spacer(Modifier.height(4.dp))
            }
            Spacer(Modifier.weight(1f))
            if (collapsed) {
                Box(Modifier.fillMaxWidth().padding(bottom = 10.dp), contentAlignment = Alignment.Center) {
                    Dot(if (model.transition != null) Info else if (model.running) Ok else Fg3, 9.dp)
                }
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
        Box(Modifier.width(1.dp).fillMaxHeight().background(Line))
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
