package com.monke.tool

import android.content.Context
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Once per process, however often the page is made. */
private val compiling = java.util.concurrent.atomic.AtomicBoolean()

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Native.load()
        CookieLogin.initialize(applicationContext)
        MemoryTrim.start(applicationContext)
        ClonerWork.load(this)
        RenderAdapter.start(applicationContext)
        // The service keeps the process, so closing Monke does not end it: ask again for every new page.
        if (savedInstanceState == null) Vault.lock()
        OrientationOverlay.applyFromConfig(this)
        Thread { runCatching { Native.ensureDisplay() } }.apply { isDaemon = true }.start()
        // Monitoring only starts when asked to: opening the app never picks a
        // leftover session back up on its own.
        val cfg = runCatching { org.json.JSONObject(Native.configJson()) }.getOrNull()
        if (cfg != null) Style.load(cfg)
        Thread { compileOnce() }.apply { isDaemon = true; priority = Thread.MIN_PRIORITY }.start()
        // Not when Android only makes the page anew, or a stop would not last.
        if (savedInstanceState == null && cfg?.optBoolean("start_on_open", false) == true && !MonkeService.allStopped()) MonkeService.start(this, everyone = false)
        setContent { MonkeTheme { if (Vault.asks) LockPage() else App() } }
    }

    /**
     * Android interprets a newly installed app until it has watched it for days. Turned into
     * machine code once per build, it is faster from the next time Monke starts.
     */
    private fun compileOnce() = runCatching<Unit> {
        if (compiling.getAndSet(true)) return@runCatching
        // It keeps the phone busy for a while, so not while clients start or move.
        val model = AppModel.get(applicationContext)
        do Thread.sleep(20_000) while (model.transition != null || model.accounts.any { toneOf(it.status, true) == Tone.Move })
        @Suppress("DEPRECATION")
        val build = packageManager.getPackageInfo(packageName, 0).lastUpdateTime
        val notes = getSharedPreferences(MonkeService.PREFS, MODE_PRIVATE)
        if (notes.getLong("compiled_build", 0) == build) return@runCatching
        val err = Native.compileApp()
        if (err.isEmpty()) notes.edit().putLong("compiled_build", build).apply()
        else Native.note("Monke could not be compiled for this phone: $err", false)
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
        Vault.left()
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
    Cloner("Client Cloner", Ico.Copy),
    Activity("Activity", Ico.Activity),
    Settings("Settings", Ico.Settings),
}

internal val VISIBLE_TABS = Tab.entries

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
    /** The same list until something about a client changes, so what shows it is left alone. */
    val clients: List<Client> by derivedStateOf { clientsOf(accounts, others) }
    /** What the last scan found, set up or not. */
    var found by mutableStateOf<List<Acc>>(emptyList())
    var scanning by mutableStateOf(false)
    var cookieClient by mutableStateOf<Client?>(null)
    var cookieError by mutableStateOf("")

    fun cookieSignIn(client: Client, cookie: String) = run(client.pkg, "Cookie login", { Native.loginCookie(client.pkg, cookie) }) { error ->
        if (error.isEmpty()) { cookieClient = null; cookieError = ""; toast("Cookie saved. Confirm sign-in in the client.") }
        else cookieError = error
    }

    var stat by mutableStateOf(Stat())
    var accounts by mutableStateOf<List<Acc>>(emptyList())
    var logs by mutableStateOf<List<LogLine>>(emptyList())
    var live by mutableStateOf(LiveTel())
    var execCheck by mutableStateOf(true)
    /** How often the card pictures are asked for, 0 = never. */
    var cardRefreshMs by mutableStateOf(1000L)
    /** New card pictures as soon as there are any, whatever [cardRefreshMs] says. */
    var cardLive by mutableStateOf(false)
    /** Width the card pictures are scaled to. */
    var cardPicturePx by mutableStateOf(240)
    /** FPS cap of the clients, 0 = none. */
    var fpsCap by mutableStateOf(0)
    var showPictures by mutableStateOf(true)
    var showBar by mutableStateOf(true)
    var dimClosed by mutableStateOf(true)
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

    val running: Boolean by derivedStateOf { transition ?: stat.running }
    val rootOk: Boolean get() = rootMsg.isEmpty() || rootMsg.startsWith("root via")

    fun toast(text: String, error: Boolean = false) {
        notice = Notice(shownText(text), error)
    }

    /** Monitoring for one account. Runs off the main thread. */
    fun watchAccount(user: String, on: Boolean): String {
        if (transition != null) return "monitoring is just changing, try again in a moment"
        return when (val out = Native.watchAccount(user, on)) {
            "!start" -> { scope.launch(Dispatchers.Main) { monitor(true, everyone = false) }; "" }
            "!stop" -> { scope.launch(Dispatchers.Main) { monitor(false) }; "" }
            else -> out
        }
    }

    fun toggleMonitoring() = monitor(!stat.running)

    private fun monitor(target: Boolean, everyone: Boolean = true) {
        if (transition != null) return
        transition = target
        transitionAt = SystemClock.elapsedRealtime()
        lastError = ""
        if (!(if (target) MonkeService.start(ctx, everyone) else MonkeService.stop(ctx))) {
            transition = null
            toast("Android did not let Monke ${if (target) "start" else "stop"} monitoring. Open Monke and try again.", error = true)
        }
    }

    var savingLogs by mutableStateOf(false)
    var clearingLogs by mutableStateOf(false)
        private set

    /** The Roblox logs of these clients in one ZIP, to send to someone. */
    fun saveLogs(of: List<Client>) {
        if (savingLogs) return
        savingLogs = true
        scope.launch {
            val out = withContext(Dispatchers.IO) { runCatching { RobloxLogs.save(ctx, of, readLogs(), versionName) } }
            savingLogs = false
            out.onSuccess { toast("Saved to $it") }.onFailure { toast("Logs not saved: ${it.message}", error = true) }
        }
    }

    /** Deletes the Roblox logs of these clients. */
    fun clearLogs(of: List<Client>) {
        if (savingLogs || clearingLogs) return
        clearingLogs = true
        scope.launch {
            val out = withContext(Dispatchers.IO) { Native.clearLogs(of.joinToString(" ") { it.pkg }) }
            clearingLogs = false
            val whose = if (of.size == 1) "Client ${of[0].letter}: " else ""
            when {
                out.startsWith("ERR ") -> toast("Logs not cleared: ${out.drop(4)}", error = true)
                out == "0" -> toast("${whose}no Roblox logs to clear")
                else -> toast("$whose$out Roblox ${if (out == "1") "log" else "logs"} cleared")
            }
        }
    }

    fun clearActivity() {
        scope.launch {
            val err = withContext(Dispatchers.IO) { Native.clearActivity() }
            if (err.isEmpty()) { logs = emptyList(); toast("Activity cleared") } else toast("Activity not cleared: $err", error = true)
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

    /** A random avatar or the old one, for one client or for all. */
    fun avatar(c: Client?, action: String, back: Boolean) = run(c?.pkg ?: ALL, action, { Native.changeAvatar(c?.user.orEmpty(), back) }) { err ->
        val whose = c?.let { ", ${it.name}" }.orEmpty()
        if (err.isNotBlank()) toast("$action$whose: $err", error = true) else toast("$action$whose: done, it shows after the next join")
    }

    fun actAll(action: String, call: () -> String) = run(ALL, action, call) { err ->
        if (err.isNotBlank()) toast("$action: $err", error = true)
    }

    /** The settings as last read, so the Settings page is there at once. */
    @Volatile
    var config: org.json.JSONObject? = null
        private set
    private var configText = ""

    /** The settings from the engine; the same object as long as they are the same. Not on the main thread. */
    @Synchronized
    fun readConfig(): org.json.JSONObject? {
        val text = runCatching { Native.configJson() }.getOrNull() ?: return null
        if (text != configText || config == null) {
            config = runCatching { org.json.JSONObject(text) }.getOrNull() ?: return null
            configText = text
        }
        return config
    }

    /** Main 1 s poll: status, accounts, logs, timers. */
    suspend fun pollOnce(tick: Int, includeLogs: Boolean) {
        if (tick % 10 == 0) runCatching { Native.syncAccounts() }
        val s = readStat()
        val a = readAccounts()
        val o = readOthers()
        // Up to 500 entries cross JNI and are split into objects each time.
        // Only the Activity page needs them; exports read a fresh copy above.
        val l = if (includeLogs) readLogs() else null
        val cfg = readConfig()
        val ec = cfg?.optBoolean("exec_check", true) ?: true
        val err = MonkeService.lastError(ctx)
        withContext(Dispatchers.Main) {
            if (l != null) logs = l
            execCheck = ec
            cardRefreshMs = cfg?.optLong("card_refresh_ms", 1000L)?.coerceIn(0L, 60_000L) ?: 1000L
            cardLive = cfg?.optBoolean("card_live", false) ?: false
            cardPicturePx = cfg?.optInt("card_picture_px", 240)?.coerceIn(160, 640) ?: 240
            fpsCap = cfg?.optInt("client_fps_cap", 0) ?: 0
            showPictures = cfg?.optBoolean("show_card_pictures", true) ?: true
            showBar = cfg?.optBoolean("show_countdown_bar", true) ?: true
            dimClosed = cfg?.optBoolean("dim_closed_cards", true) ?: true
            Screens.pictureWidth = cardPicturePx
            if (cfg != null) Style.load(cfg)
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
    // Saved: a new resolution or text size starts the activity anew.
    var tab by rememberSaveable { mutableStateOf(Tab.Clients) }
    var opened by rememberSaveable { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            var tick = 0
            while (true) {
                // The engine works without this; it is only for whoever looks.
                if (MainActivity.shown || model.transition != null) model.pollOnce(tick++, includeLogs = tab == Tab.Activity && opened == null)
                delay(1_000)
            }
        }
    }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                if (MainActivity.shown) {
                    ClientResources.refresh(ctx, model)
                }
                delay(2_000)
            }
        }
    }
    LaunchedEffect(model.rootOk) {
        // Clients that are open already show up as soon as Monke does.
        if (model.rootOk) withContext(Dispatchers.IO) { runCatching { Screens.ensure(ctx) } }
    }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                if (MainActivity.shown) runCatching { Screens.look(model.clients.filter { it.open && !it.outside }.map { it.pkg }.toSet()) }
                delay(5_000)
            }
        }
    }
    LaunchedEffect(opened) {
        if (opened != null) withContext(Dispatchers.IO) {
            while (true) {
                if (MainActivity.shown) Screens.refreshVisibility()
                delay(500)
            }
        }
    }
    LaunchedEffect(tab) {
        if (tab == Tab.Clients) withContext(Dispatchers.IO) {
            while (true) {
                // The dark page behind an opened client needs no new pictures.
                val live = model.cardLive
                val every = model.cardRefreshMs
                if ((live || every > 0) && model.showPictures && MainActivity.shown && opened == null) {
                    val began = SystemClock.elapsedRealtime()
                    Screens.refresh(model.clients.filter { it.open && !it.outside }.map { it.pkg }.toSet())
                    val took = SystemClock.elapsedRealtime() - began
                    // Live: up to 10 a second, but never more than a third of the time, so a busy phone gets fewer.
                    delay(if (live) maxOf(100 - took, took * 2) else every)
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

    val show = { t: Tab ->
        opened = null
        tab = t
    }
    // Only Back goes to a visible live client. Home/Recents remain Android's.
    BackHandler(opened != null || tab != Tab.Clients) {
        val pkg = opened
        if (pkg != null && Screens.visible[pkg] == true) Screens.key(pkg, android.view.KeyEvent.KEYCODE_BACK)
        else if (pkg != null) opened = null else tab = Tab.Clients
    }
    // Only the opened client, or the frame would be made anew whenever any of them changes.
    val client = model.watch(opened) { clients.find { it.pkg == opened } }
    // Uninstalled while it was open: the page is back, and its pictures go on.
    val gone = client == null && model.watch(opened) { opened != null && clients.isNotEmpty() }
    LaunchedEffect(gone) { if (gone) opened = null }
    // The chosen client's tile goes back to the page.
    val choose = { pkg: String -> opened = if (opened == pkg) null else pkg }
    BoxWithConstraints(Modifier.fillMaxSize().background(Night)) {
        // Through the density, or a new "Size of everything" would count only after a restart.
        val (wide, high) = with(LocalDensity.current) { constraints.maxWidth.toDp() to constraints.maxHeight.toDp() }
        val wc = widthClassOf(wide)
        CompositionLocalProvider(LocalWidthClass provides wc, LocalShort provides (high < 600.dp)) {
            val compact = wc == WidthClass.Compact
            val tiles = Style.skin.tiles
            Scene()
            Column(Modifier.fillMaxSize()) {
                TopBar(model, tab, show)
                if (compact && tiles) ClientTiles(model, opened, rail = false, choose)
                Row(Modifier.weight(1f)) {
                    if (!compact && tiles) ClientTiles(model, opened, rail = true, choose)
                    val side = if (compact) 12.dp else EDGE
                    BoxWithConstraints(Modifier.weight(1f).fillMaxHeight().padding(start = if (compact || !tiles) side else 12.dp, end = side, top = if (compact) 0.dp else 4.dp)) {
                        // Behind an opened client the page is kept as it is, but not drawn.
                        val covered = client != null
                        Box(
                            Modifier.fillMaxSize().layout { page, room ->
                                val p = page.measure(room)
                                layout(p.width, p.height) { if (!covered) p.place(0, 0) }
                            },
                        ) {
                            when (tab) {
                                Tab.Clients -> ClientsPage(model) { opened = it }
                                Tab.Cloner -> ClonerPage()
                                Tab.Settings -> SettingsPage(model)
                                Tab.Activity -> ActivityPage(model)
                            }
                        }
                        val pageW = maxWidth
                        val pageH = maxHeight - 12.dp
                        if (client != null) Box(Modifier.padding(bottom = 12.dp)) {
                            ClientPreview(model, client, pageW, pageH, show = { opened = it }) { opened = null }
                        }
                        NoticeHost(model, Modifier.align(Alignment.BottomCenter).padding(bottom = 18.dp))
                        cookieClientDialog(model)
                    }
                }
                if (compact) BottomNav(tab, show)
            }
        }
    }
}
