package com.monke.tool

import android.content.Context
import android.content.Intent
import android.graphics.PixelFormat
import android.os.SystemClock
import android.view.Gravity
import android.view.WindowManager
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.savedstate.SavedStateRegistry
import androidx.savedstate.SavedStateRegistryController
import androidx.savedstate.SavedStateRegistryOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Same widths as PANEL_DP and PANEL_NARROW_DP in engine/src/clients.rs. */
private val WIDE = 150.dp
private val NARROW = 36.dp

/**
 * The panel at the right edge, next to the clients. It never takes the focus, so
 * the client someone plays in stays in front. It is up while monitoring is on
 * (user decision), no client covers its place, and Monke itself is not on screen.
 */
internal object PanelOverlay {
    /** Set by MainActivity: its own screen has all of this already. */
    @Volatile
    var monkeInFront = false

    private var window: Window? = null
    private var started = false

    /** Runs until the process ends; idle while the setting is off. */
    fun start(ctx: Context) {
        val app = ctx.applicationContext
        val model = AppModel.get(app)
        synchronized(this) {
            if (started) return
            started = true
        }
        model.scope.launch(Dispatchers.IO) {
            Native.load()
            var wanted = false
            while (true) {
                val cfg = runCatching { JSONObject(Native.configJson()) }.getOrDefault(JSONObject())
                val allowed = cfg.optBoolean("panel", true) && !monkeInFront && android.provider.Settings.canDrawOverlays(app)
                if (allowed) model.pollClients()
                val covered = allowed && runCatching { Native.panelCovered() }.getOrDefault(false)
                // Read again: the button may have been used during the shell calls.
                val narrow = runCatching { JSONObject(Native.configJson()) }.getOrDefault(cfg).optBoolean("panel_narrow", false)
                withContext(Dispatchers.Main) {
                    model.panelNarrow = narrow
                    // Also while it stops, so the button can say so.
                    wanted = allowed && !monkeInFront && (model.running || model.transition != null)
                    if (wanted && !covered) show(app, model) else hide(app)
                }
                // Soon back after Monke's own screen was in front for a moment.
                delay(if (wanted || model.running) 1_000 else 3_000)
            }
        }
    }

    /** Main thread. Gone at once when Monke opens, not at the next poll. */
    fun hide(ctx: Context) {
        val w = window ?: return
        window = null
        runCatching { manager(ctx).removeView(w.view) }
        w.end()
    }

    private fun show(app: Context, model: AppModel) {
        if (window != null) return
        val w = Window(app)
        w.view.setContent { MonkeTheme { Panel(app, model) } }
        val p = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT, WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT,
        )
        p.gravity = Gravity.END or Gravity.CENTER_VERTICAL
        p.title = "Monke panel"
        runCatching { manager(app).addView(w.view, p) }.onSuccess { window = w }.onFailure { w.end() }
    }

    private fun manager(ctx: Context) = ctx.applicationContext.getSystemService(Context.WINDOW_SERVICE) as WindowManager

    /** Compose needs these owners; an activity normally brings them. */
    private class Window(ctx: Context) : SavedStateRegistryOwner {
        private val registry = LifecycleRegistry(this)
        private val saved = SavedStateRegistryController.create(this)
        override val lifecycle: Lifecycle get() = registry
        override val savedStateRegistry: SavedStateRegistry get() = saved.savedStateRegistry
        val view = ComposeView(ctx)

        init {
            saved.performRestore(null)
            view.setViewTreeLifecycleOwner(this)
            view.setViewTreeSavedStateRegistryOwner(this)
            registry.currentState = Lifecycle.State.RESUMED
        }

        fun end() {
            registry.currentState = Lifecycle.State.DESTROYED
        }
    }
}

private fun openMonke(ctx: Context) {
    val intent = Intent(ctx, MainActivity::class.java)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
    runCatching { ctx.startActivity(intent) }
}

@Composable
private fun Panel(ctx: Context, model: AppModel) {
    var selected by remember { mutableStateOf("") }
    val clients = model.clients
    val current = clients.find { it.pkg == selected } ?: clients.firstOrNull()

    LaunchedEffect(Unit) {
        while (true) {
            delay(250)
            model.now = SystemClock.elapsedRealtime()
        }
    }
    LaunchedEffect(Unit) {
        while (true) {
            model.live = withContext(Dispatchers.IO) { readLiveTel() }
            delay(3_000)
        }
    }
    // As tall as the space between the status bar and the navigation bar, with
    // square corners, so nothing behind it shows next to the clients.
    val frame = Modifier.fillMaxHeight().background(Surface1).border(1.dp, LineStrong)
    CompositionLocalProvider(LocalTextStyle provides LocalTextStyle.current.copy(lineHeight = 1.25.em, letterSpacing = 0.sp)) {
        if (model.panelNarrow) {
            NarrowPanel(model, frame.width(NARROW)) { selected = it }
        } else {
            WidePanel(ctx, model, clients, current, frame.width(WIDE)) { selected = it }
        }
    }
}

@Composable
private fun NarrowPanel(model: AppModel, modifier: Modifier, select: (String) -> Unit) {
    Column(modifier.verticalScroll(rememberScrollState()).padding(vertical = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Spacer(Modifier.height(4.dp))
        Mark(22.dp)
        IconTap(Ico.Panel, "Open the panel") { model.usePanelNarrow(false) }
        MonitoringButton(model) { label, icon, danger, busy, onClick ->
            if (busy) Box(Modifier.size(36.dp), contentAlignment = Alignment.Center) { Spinner(Fg2, 13.dp) }
            else IconTap(icon, label, if (danger) Err else Fg2, onClick = onClick)
        }
        phoneLoad(model.live).forEach { (name, pct) ->
            Column(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(name, color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false)
                Text("$pct%", color = Fg, fontSize = MICRO, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false)
                LoadBar(pct)
            }
        }
        model.clients.forEach { c ->
            val timing = model.accounts.find { it.pkg == c.pkg }?.let { model.timingOf(it) }
            val missing = timing?.execMissing == true
            Column(
                Modifier.fillMaxWidth().heightIn(min = 44.dp)
                    .clickable(role = Role.Button) {
                        select(c.pkg)
                        model.usePanelNarrow(false)
                    }
                    .semantics { contentDescription = "${c.name}, ${c.status}${if (missing) ", executor not loaded" else ""}" },
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Text(c.letter, color = Fg, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
                Spacer(Modifier.height(3.dp))
                if (model.pending.containsKey(c.pkg)) Spinner(Fg2, 9.dp) else Dot(if (missing) Warn else toneOf(c, model.running).color, 8.dp)
                timing?.secs?.let { Text("${it}s", color = if (missing) Warn else Fg3, fontSize = MICRO, maxLines = 1, softWrap = false) }
            }
        }
    }
}

@Composable
private fun WidePanel(ctx: Context, model: AppModel, clients: List<Client>, current: Client?, modifier: Modifier, select: (String) -> Unit) {
    Column(modifier) {
        Row(Modifier.fillMaxWidth().padding(start = 7.dp, top = 3.dp), verticalAlignment = Alignment.CenterVertically) {
            Mark(22.dp)
            Spacer(Modifier.width(6.dp))
            Column(Modifier.weight(1f)) {
                Text("Monke", color = Fg, fontSize = BODY, maxLines = 1, softWrap = false, fontFamily = Display, fontWeight = FontWeight.Bold)
                Text(
                    if (model.running) "On, ${fmtSession(model.stat.uptimeSecs)}" else "Off",
                    color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis,
                )
            }
            IconTap(Ico.Home, "Open Monke", size = 28.dp) { openMonke(ctx) }
            IconTap(Ico.Narrow, "Make the panel narrow", size = 26.dp) { model.usePanelNarrow(true) }
        }
        Column(Modifier.padding(start = 4.dp, end = 4.dp, top = 4.dp, bottom = 2.dp)) {
            MonitoringButton(model) { label, icon, danger, busy, onClick -> PanelButton(label, icon, danger = danger, busy = busy, onClick = onClick) }
        }
        Row(Modifier.padding(start = 8.dp, end = 8.dp, bottom = 5.dp), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
            phoneLoad(model.live).forEach { (name, pct) ->
                Column(Modifier.weight(1f)) {
                    Text(name, color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false)
                    Text("$pct%", color = Fg, fontSize = MICRO, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false)
                    Spacer(Modifier.height(2.dp))
                    LoadBar(pct)
                }
            }
        }
        Divider()
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            model.notice?.let { n ->
                LaunchedEffect(n.id) {
                    delay(if (n.error) 8_000 else 4_000)
                    if (model.notice?.id == n.id) model.notice = null
                }
                Text(
                    n.text, color = if (n.error) Err else Fg2, fontSize = MICRO, maxLines = 5, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.clickable { model.notice = null }.padding(horizontal = 10.dp, vertical = 6.dp),
                )
            }
            clients.forEach { c -> ClientRow(model, c, c.pkg == current?.pkg) { select(c.pkg) } }
            if (current != null) {
                Pairs(Modifier.background(Surface2).padding(horizontal = 4.dp, vertical = 5.dp)) {
                    ClientActions(model, current) { label, icon, armed, busy, enabled, danger, onClick ->
                        PanelButton(label, icon, danger = danger || armed, busy = busy, enabled = enabled, onClick = onClick)
                    }
                }
            }
        }
        Divider()
        Text("All clients", color = Fg3, fontSize = MICRO, modifier = Modifier.padding(start = 8.dp, top = 4.dp))
        Pairs(Modifier.padding(start = 4.dp, end = 4.dp, top = 3.dp, bottom = 5.dp)) { Everything(model) }
    }
}

private fun phoneLoad(t: LiveTel) = listOf("RAM" to (t.ramPct10 + 5) / 10, "CPU" to t.cpuPct, "Disk" to t.diskPct)

@Composable
private fun LoadBar(pct: Int) {
    Box(Modifier.fillMaxWidth().height(3.dp).background(Surface4, RoundedCornerShape(2.dp))) {
        Box(Modifier.fillMaxWidth(pct.coerceIn(0, 100) / 100f).fillMaxHeight().background(loadColor(pct.toFloat()), RoundedCornerShape(2.dp)))
    }
}

/** Start or stop monitoring. Draws label, icon, danger, busy, onClick. Stopping closes every client, so it asks. */
@Composable
private fun MonitoringButton(model: AppModel, button: @Composable (String, Ico, Boolean, Boolean, () -> Unit) -> Unit) {
    val (armed, confirm) = rememberConfirm()
    val on = model.running
    val label = when (model.transition) {
        true -> "Starting…"
        false -> "Stopping…"
        null -> if (armed == "stop") "Tap again" else if (on) "Stop monitoring" else "Start monitoring"
    }
    button(label, if (on) Ico.Square else Ico.Play, armed == "stop", model.transition != null) {
        if (!on || confirm("stop")) model.toggleMonitoring()
    }
}

@Composable
private fun ClientRow(model: AppModel, c: Client, on: Boolean, onClick: () -> Unit) {
    val tone = toneOf(c, model.running)
    val account = model.accounts.find { it.pkg == c.pkg }
    val timing = account?.let { model.timingOf(it) }
    val missing = timing?.execMissing == true
    Row(
        Modifier.fillMaxWidth().heightIn(min = 34.dp)
            .background(if (on) Surface3 else Color.Transparent)
            .selectable(on, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(c.letter, color = if (on) Accent else Fg3, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold, modifier = Modifier.width(17.dp))
        Column(Modifier.weight(1f)) {
            Text(c.name, color = if (c.user == null) Fg3 else Fg, fontSize = META, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Row(verticalAlignment = Alignment.CenterVertically) {
                val busy = model.pending[c.pkg]
                if (busy != null) Spinner(Fg2, 7.dp) else Dot(tone.color, 7.dp)
                Spacer(Modifier.width(5.dp))
                Text(
                    busy ?: c.status, color = if (tone == Tone.Bad) Err else Fg3, fontSize = MICRO, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
                )
                // A countdown while something is awaited, else the time in game.
                val time = timing?.secs?.let { "${it}s" } ?: shortTime(account?.uptime.orEmpty())
                Text(time, color = if (missing && timing?.forExec == true) Warn else Fg3, fontSize = MICRO, maxLines = 1, softWrap = false)
            }
            if (missing) {
                Text("Executor not loaded", color = Warn, fontSize = MICRO, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
            } else if (model.execCheck && account?.exec == "loaded") {
                Text("Executor loaded", color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false)
            }
        }
    }
}

/** "1h 02m 03s" without the seconds, which leave no room for the status. */
internal fun shortTime(t: String) = if ('h' in t) t.substringBeforeLast(' ') else t

/** Two buttons of the same width per row; an odd last one takes the whole row. */
@Composable
private fun Pairs(modifier: Modifier, content: @Composable () -> Unit) {
    Layout(content, modifier.fillMaxWidth()) { items, room ->
        val gap = 4.dp.roundToPx()
        val half = (room.maxWidth - gap) / 2
        val placed = items.mapIndexed { i, m ->
            m.measure(Constraints.fixedWidth(if (i == items.lastIndex && i % 2 == 0) room.maxWidth else half))
        }
        val rows = placed.chunked(2)
        layout(room.maxWidth, rows.sumOf { r -> r.maxOf { it.height } } + gap * (rows.size - 1).coerceAtLeast(0)) {
            var y = 0
            rows.forEach { r ->
                r.forEachIndexed { i, p -> p.placeRelative(i * (half + gap), y) }
                y += r.maxOf { it.height } + gap
            }
        }
    }
}

/** The buttons that act on every client. */
@Composable
private fun Everything(model: AppModel) {
    val (armed, confirm) = rememberConfirm()
    val doing = model.pending[AppModel.ALL]
    val free = doing == null
    val open = model.clients.any { it.isOpen }
    PanelButton("Front", Ico.Front, busy = doing == "All to front", enabled = free && model.clients.any { it.open }) {
        model.actAll("All to front") { Native.frontAllClients() }
    }
    // Locked accounts are left out of it.
    PanelButton("Open", Ico.Play, busy = doing == "Open all", enabled = free && model.canOpenAny) {
        model.actAll("Open all") { Native.openAllClients(false) }
    }
    PanelButton(if (armed == "close") "Sure?" else "Close", Ico.X, danger = armed == "close", busy = doing == "Close all", enabled = free && open) {
        if (confirm("close")) model.actAll("Close all") { Native.closeAllClients() }
    }
    PanelButton(if (armed == "logout") "Sure?" else "Log out", Ico.LogOut, danger = true, busy = doing == "Log out all", enabled = free && model.accounts.isNotEmpty()) {
        if (confirm("logout")) model.actAll("Log out all") { Native.logoutAllAccounts() }
    }
}

@Composable
private fun IconTap(icon: Ico, label: String, color: Color = Fg2, size: Dp = 36.dp, onClick: () -> Unit) {
    Box(
        Modifier.size(size).clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Icon(icon, color, 15.dp) }
}

/** Small enough for two next to each other in the panel. */
@Composable
private fun PanelButton(text: String, icon: Ico, danger: Boolean = false, busy: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val color = if (danger) Err else Fg
    Row(
        Modifier.fillMaxWidth().height(28.dp).clip(RoundedCornerShape(RADIUS_PILL)).background(Surface3)
            .clickable(enabled = enabled && !busy, role = Role.Button, onClick = onClick)
            .alpha(if (enabled || busy) 1f else 0.45f)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (busy) Spinner(color, 11.dp) else Icon(icon, color, 11.dp)
        Spacer(Modifier.width(4.dp))
        Text(text, color = color, fontSize = MICRO, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
    }
}

/** Draws one button: label, icon, armed, busy, enabled, danger, onClick. */
internal typealias ActionButton = @Composable (String, Ico, Boolean, Boolean, Boolean, Boolean, () -> Unit) -> Unit

/** The actions that fit a client's state. The panel and the app draw them differently. */
@Composable
internal fun ClientActions(model: AppModel, c: Client, button: ActionButton) {
    val (armed, confirm) = rememberConfirm()
    val doing = model.pending[c.pkg]

    @Composable
    fun one(label: String, icon: Ico, ask: Boolean = false, call: () -> String) {
        val key = c.pkg + label
        val isArmed = armed == key
        button(if (isArmed) "Sure?" else label, icon, isArmed, doing == label, doing == null, ask) {
            if (!ask || confirm(key)) model.act(c.pkg, c.name, label, call)
        }
    }

    if (c.open) one("Front", Ico.Front) { Native.frontClient(c.pkg) }
    val user = c.user
    if (user == null) {
        if (c.isOpen) {
            one("Close", Ico.X) { Native.closeClient(c.pkg) }
            one("Restart", Ico.Rotate) { Native.openClient(c.pkg) }
        } else {
            one("Open", Ico.Play) { Native.openClient(c.pkg) }
        }
        return
    }
    if (c.isOpen) one("Close", Ico.X) { Native.stopAccount(user) } else one("Open", Ico.Play) { Native.openAccount(user) }
    if (c.mode == ClientMode.Blocked) {
        // "Banned" is one game's ban; Roblox itself has nothing to add.
        if (c.status != "Banned") one("Recheck", Ico.Refresh) { Native.checkAccount(user) }
    } else if (c.isOpen) {
        one(c.joinLabel, Ico.Rotate) { Native.rejoinAccount(user) }
    }
    one("Log out", Ico.LogOut, ask = true) { Native.logoutAccount(user) }
}
