package com.monke.tool

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.withFrameNanos
import androidx.compose.runtime.mutableFloatStateOf
import android.os.SystemClock
import kotlinx.coroutines.delay
import kotlin.math.abs
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Something worked out from the model. The caller is drawn anew only when the result changes, not
 * with every poll and tick. [keys]: what else [read] uses.
 */
@Composable
internal fun <T> AppModel.watch(vararg keys: Any?, read: AppModel.() -> T): T =
    remember(this, *keys) { derivedStateOf { read() } }.value

/** Changes every second: read it only where the number or the bar is drawn. */
private fun AppModel.secondsLeft(t: TimerBase): Int = (t.secs - ((now - t.at) / 1000L).toInt()).coerceAtLeast(0)

/** "1h 02m 03s" without the seconds. */
private fun shortTime(t: String) = if ('h' in t) t.substringBeforeLast(' ') else t

/**
 * What a card and the opened client say about a client. Without the seconds of a countdown, the
 * time and the fps, so it stays equal while only those change.
 */
internal data class Look(
    val word: String, val tone: Tone,
    val more: String = "", val moreColor: Color = Fg3,
    /** The countdown that belongs to [word]. */
    val wordTimer: TimerBase? = null,
    /** The countdown that belongs to [more]. */
    val moreTimer: TimerBase? = null,
    /** [more] explains [word] and belongs beside it; else it is about something else. */
    val explains: Boolean = false,
) {
    val timer: TimerBase? get() = wordTimer ?: moreTimer
    val line: Color get() = if (tone != Tone.Bad && moreColor == Warn) Warn else tone.color
}

/** [live]: for the opened client, which always has a picture. */
internal fun AppModel.lookOf(c: Client, live: Boolean = false): Look {
    val tone = toneOf(c, running)
    val a = accounts.find { it.pkg == c.pkg } ?: return when {
        !c.open -> Look("Closed", tone, "Nobody is signed in", explains = true)
        live -> Look("Not signed in", tone, "Sign in on the picture", explains = true)
        else -> Look("Not signed in", tone, "Tap to sign in", explains = true)
    }
    val timer = timerBases[a.user]
    val execMissing = execCheck && a.exec.isNotEmpty() && a.exec != "loaded"
    val forExec = timer?.kind == "exec"
    val word = when {
        timer != null && !forExec -> a.status
        !c.open && a.status == "Idle" -> if (a.skipped) "Not monitored" else "Closed by you"
        !c.open && a.status == "Offline" && !running -> "Closed"
        else -> a.status
    }
    val (more, color) = when {
        c.outside -> "Not inside Monke, open it again" to Warn
        execMissing -> "Executor not loaded" to Warn
        a.status == "Login expired" -> "Sign in again" to Err
        a.status == "Locked" -> "Roblox locked this account" to Err
        a.status == "Banned" -> "Banned from this game" to Err
        tone == Tone.Bad && running -> "Monke starts it again" to Err
        c.open && running && a.skipped -> "Not monitored" to Fg3
        execCheck && a.exec == "loaded" && (live || Style.skin.executor) -> "Executor loaded" to Fg3
        else -> "" to Fg3
    }
    return Look(word, tone, more, color, timer.takeIf { !forExec }, timer.takeIf { forExec && execMissing && !c.outside }, explains = tone == Tone.Bad && !c.outside && !execMissing)
}

// ---- actions ---------------------------------------------------------------

/** [ask]: the first tap turns the button into [asks]. */
private class Action(
    val label: String, val icon: Ico, val ask: Boolean = false, val danger: Boolean = false,
    val enabled: Boolean = true, val main: Boolean = false, val asks: String = "Sure?", val ui: (() -> Unit)? = null, val call: () -> String,
)

/** Every action of a client, always in the same places. [all]: with Rejoin, which cards have no room for. */
private fun actionsOf(model: AppModel, c: Client, all: Boolean): List<Action> {
    val user = c.user ?: return listOf(
        Action("Cookie login", Ico.User, ui = { model.cookieError = ""; model.cookieClient = c }) { "" },
        Action("Open", Ico.Play, enabled = !c.isOpen, main = true) { Native.openClient(c.pkg) },
        Action("Restart", Ico.Rotate, enabled = c.isOpen) { Native.openClient(c.pkg) },
        Action("Close", Ico.X, enabled = c.isOpen) { Native.closeClient(c.pkg) },
        // Without an account to take off the list, it is the app that goes.
        Action("Delete", Ico.Trash, ask = true, danger = true, asks = "Uninstall?") { Native.uninstallClient(c.pkg) },
    )
    val watch = if (c.watched) Action("Stop", Ico.Stop, main = true) { model.watchAccount(user, false) }
    else Action("Start", Ico.Start, enabled = c.mode != ClientMode.Blocked, main = true) { model.watchAccount(user, true) }
    val join = Action(if (c.isOpen) c.joinLabel else "Join", Ico.Rotate, enabled = c.mode != ClientMode.Blocked) { Native.rejoinAccount(user) }
    return listOfNotNull(
        watch,
        join.takeIf { all },
        if (c.isOpen) Action("Close", Ico.X) { Native.stopAccount(user) } else Action("Open", Ico.Play) { Native.openAccount(user) },
        Action("Kill", Ico.Skull, ask = true, danger = true, enabled = c.isOpen) { Native.killAccount(user) },
        Action("Recheck", Ico.Check) { Native.checkAccount(user) },
        Action("Cookie login", Ico.User, ui = { model.cookieError = ""; model.cookieClient = c }) { "" },
        Action("Log out", Ico.LogOut, ask = true, danger = true) { Native.logoutAccount(user) },
        Action("Delete", Ico.Trash, ask = true, danger = true) { Native.deleteAccount(user) },
    )
}

/** All buttons of a client, below each other or in a grid. */
@Composable
internal fun Actions(
    model: AppModel, c: Client, fontSize: TextUnit, height: Dp, gap: Dp, columns: Int = 1, face: Face = ButtonFace,
    all: Boolean = false, words: CardWords = CardWords.Both,
) {
    val (armed, confirm) = rememberConfirm()
    val doing = model.pending[c.pkg]
    val buttons = actionsOf(model, c, all).map<Action, @Composable (Modifier) -> Unit> { a ->
        { m ->
            // The second tap counts only for the same client, with the same meaning.
            val key = c.pkg + a.label + a.asks
            val sure = armed == key
            val busy = doing == a.label
            GroupButton(
                if (sure) a.asks else a.label, a.icon, fontSize, m.height(height),
                if (a.danger || sure) Err else Fg, busy || doing == null && a.enabled, busy,
                start = columns == 1 && words == CardWords.Both, main = a.main, face = face,
                // The question is always asked in words.
                words = if (sure && !busy) CardWords.Words else words,
            ) { if (!a.ask || confirm(key)) { if (a.ui != null) a.ui.invoke() else model.act(c.pkg, c.name, a.label, a.call) } }
        }
    }
    Grid(columns, buttons, gap)
}

// ---- the page --------------------------------------------------------------

private val CARD_GAP = 9.dp
/** Room for the words, a strip of the picture and two rows of buttons. */
private val CARD_LEAST = 192.dp

/** A row of buttons on a card with the gap above it. */
private val ROW = 33.dp

/** Icons alone need one row and not two. */
private fun oneRow(s: Skin, count: Int) = s.words == CardWords.Icons && s.buttons == CardButtons.Bottom && count <= 6

@Composable
internal fun ClientsPage(model: AppModel, open: (String) -> Unit) {
    val first = Style.skin.troubleFirst
    // The fps change all the time; TimeLine reads them itself.
    val clients = model.watch(first) {
        val all = clients.map { it.copy(fps = 0) }
        if (first) all.sortedBy { if (toneOf(it, running) == Tone.Bad) 0 else 1 } else all
    }
    val wc = LocalWidthClass.current
    val compact = wc == WidthClass.Compact
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val room = maxHeight - (if (wc == WidthClass.Expanded) 42.dp else 82.dp) - 12.dp
        val wide = maxWidth
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            Head(model)
            CpuBreakdown()
            Spacer(Modifier.height(8.dp))
            Problems(model)
            Found(model)
            if (clients.isEmpty()) {
                Card(Modifier.fillMaxWidth()) {
                    Text("No Roblox client found on this phone. Install Roblox or a clone of it, then scan the phone.", color = Fg2, fontSize = BODY, lineHeight = 18.sp)
                    Spacer(Modifier.height(12.dp))
                    PrimaryButton(if (model.scanning) "Scanning…" else "Scan phone", Ico.Scan, danger = false, busy = model.scanning) { model.scan() }
                }
            } else {
                val wanted = Style.skin.columns
                val columns = when {
                    // Never so many that the buttons have no room for their words.
                    wanted > 0 -> minOf(wanted, ((wide + CARD_GAP) / (200.dp + CARD_GAP)).toInt().coerceAtLeast(1))
                    compact -> 1
                    clients.size >= 5 && wide >= 270.dp * 3 + CARD_GAP * 2 -> 3
                    else -> 2
                }
                // Up to two rows share the page's height, but a card is never higher than its picture.
                val actionCount = clients.maxOf { actionsOf(model, it, false).size }
                val minimum = cardMinimumHeight(actionCount, Style.skin.buttons != CardButtons.Bottom, model.showPictures, Style.skin.words == CardWords.Icons).dp
                val rows = (clients.size + columns - 1) / columns
                val shape = (wide - CARD_GAP * (columns - 1)) / columns * (9f / 16f)
                val height = when {
                    !model.showPictures -> CARD_LEAST - 44.dp
                    compact || rows > 2 -> shape.coerceIn(CARD_LEAST, 260.dp)
                    else -> minOf((room - CARD_GAP * (rows - 1)) / rows, maxOf(shape, CARD_LEAST + 8.dp)).coerceAtLeast(CARD_LEAST)
                }.times(Style.skin.tall / 100f).coerceAtLeast(
                    // Never without room for the words and the buttons.
                    minimum,
                )
                val cards = clients.map<Client, @Composable (Modifier) -> Unit> { c ->
                    { m -> key(c.pkg) { ClientCard(model, c, m.height(height)) { open(c.pkg) } } }
                }
                Grid(columns, cards, CARD_GAP)
            }
            Spacer(Modifier.height(12.dp))
        }
    }
}

/** How many are in the game, and what to do if there is nobody. */
@Composable
private fun CpuBreakdown() {
    val text = ClientResources.cpuBreakdown
    if (text.isNotEmpty()) Text(text, Modifier.padding(top = 5.dp), color = Fg3, fontSize = MICRO, lineHeight = 14.sp)
}

private fun AppModel.headline(): Pair<String, String> {
    if (accounts.isEmpty()) return "No accounts yet" to "Sign in to Roblox in a client and Monke adds it here."
    val total = accounts.count { !it.skipped || !running }
    val inGame = accounts.count { toneOf(it.status, running) == Tone.Ok }
    return "$inGame of $total in game" to when {
        !running -> "Monitoring is off"
        !stat.running -> "Starting…"
        else -> "${fmtSession(stat.uptimeSecs)}, ${if (stat.rejoins == 0) "no" else stat.rejoins} ${if (stat.rejoins == 1) "rejoin" else "rejoins"}"
    }
}

@Composable
private fun Head(model: AppModel) {
    val wc = LocalWidthClass.current
    val buttons = allActions(model)
    if (wc == WidthClass.Expanded) {
        Row(Modifier.fillMaxWidth().height(34.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
            Headline(model, Modifier.weight(1f).padding(end = 4.dp), tight = true)
            // Fixed widths: "Sure?" must not move the buttons under the finger.
            buttons.zip(listOf(94.dp, 92.dp, 112.dp, 108.dp, 140.dp, 112.dp)).forEach { (button, width) -> button(Modifier.width(width)) }
        }
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (wc == WidthClass.Compact) {
            Headline(model, Modifier.fillMaxWidth())
            if (Style.skin.meters) Meters(model)
        } else {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Headline(model, Modifier.weight(1f).padding(end = 12.dp))
                if (Style.skin.meters) Meters(model)
            }
        }
        Grid(if (wc == WidthClass.Compact) 2 else 3, buttons, 7.dp)
    }
}

/** Its own function, so the running time redraws only this. */
@Composable
private fun Headline(model: AppModel, modifier: Modifier, tight: Boolean = false) {
    val (title, sub) = model.watch { headline() }
    if (tight) Column(modifier) {
        // Beside the buttons there is only room for them below each other.
        FitText(title, Fg, 17.sp, fontWeight = FontWeight.Bold, lineHeight = 20.sp)
        FitText(sub, Fg3, MICRO, lineHeight = 13.sp)
    } else TitleLine(title, sub, modifier)
}

/** The buttons for all clients, for the caller to arrange. */
@Composable
private fun allActions(model: AppModel): List<@Composable (Modifier) -> Unit> {
    val signedIn = model.watch { accounts.isNotEmpty() }
    val doing = model.pending[AppModel.ALL]
    val (armed, confirm) = rememberConfirm()
    fun button(label: String, icon: Ico, on: Boolean, color: Color = Fg, ask: Boolean = false, call: () -> String): @Composable (Modifier) -> Unit = { m ->
        val busy = doing == label
        GroupButton(if (armed == label) "Sure?" else label, icon, BODY, m.height(34.dp), if (armed == label) Err else color, busy || doing == null && on, busy) {
            if (!ask || confirm(label)) model.actAll(label, call)
        }
    }
    @Composable
    fun avatars(label: String, icon: Ico, back: Boolean): @Composable (Modifier) -> Unit = { m ->
        val busy = doing == label
        GroupButton(if (armed == label) "Sure?" else label, icon, BODY, m.height(34.dp), if (armed == label) Err else Fg, busy || doing == null && signedIn, busy) {
            if (confirm(label)) model.avatar(null, label, back)
        }
    }
    return listOf(
        // "Open all" leaves locked accounts out.
        button("Open all", Ico.Play, model.watch { clients.any { !it.isOpen && it.mode != ClientMode.Blocked } }) { Native.openAllClients(false) },
        button("Close all", Ico.X, model.watch { clients.any { it.isOpen } }, ask = true) { Native.closeAllClients() },
        { m -> GroupButton("Scan phone", Ico.Scan, BODY, m.height(34.dp), busy = model.scanning) { model.scan() } },
        button("Log out all", Ico.LogOut, signedIn, Err, ask = true) { Native.logoutAllAccounts() },
        avatars("Random avatars", Ico.Shirt, back = false),
        avatars("Old avatars", Ico.Undo, back = true),
    )
}

@Composable
private fun Problems(model: AppModel) {
    val ctx = LocalContext.current
    val below = Modifier.padding(bottom = CARD_GAP)
    if (model.watch { lastError.isNotEmpty() && !running }) Banner(Err, "Monitoring did not start", shownText(model.lastError), modifier = below)
    if (!model.rootOk) Banner(
        Err, "Monke needs root access",
        "Without it Monke can’t open clients or see how they are doing. Switch root on for this phone, allow Monke Tool in the root app if it has one, then try again.\n${model.rootMsg}",
        "Try again", below,
    ) { model.retryRoot() }
    if (model.rootOk && Screens.problem.isNotEmpty()) Banner(
        Err, "Clients can’t run inside Monke right now",
        "They open on the phone’s own screen instead. ${Screens.problem}",
        "Try again", below,
    ) { model.retryScreens() }
    if (!model.overlayOk) Banner(Warn, "Allow Monke to draw over other apps", "It needs this to keep the phone in landscape.", "Open settings", below) {
        val i = android.content.Intent(
            android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
            android.net.Uri.parse("package:${ctx.packageName}"),
        ).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
        runCatching { ctx.startActivity(i) }
    }
}

/** Accounts a scan found that Monke does not look after yet. */
@Composable
private fun Found(model: AppModel) {
    val new = model.watch {
        val known = accounts.map { it.pkg }.toSet()
        found.filter { it.pkg !in known }
    }
    if (new.isEmpty()) return
    Column(Modifier.padding(bottom = CARD_GAP).fillMaxWidth().panel().padding(horizontal = 14.dp, vertical = 8.dp)) {
        Section("Found on this phone", "Not added yet")
        new.forEachIndexed { i, f ->
            if (i > 0) Divider()
            Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).padding(end = 10.dp)) {
                    FitText(Client(f.pkg, f.user, "", false).name, Fg, BODY, fontWeight = FontWeight.SemiBold, lineHeight = 17.sp)
                    FitText(f.pkg, Fg3, MICRO, lineHeight = 14.sp)
                }
                GhostButton("Add", Ico.Plus, busy = model.pending[f.pkg] == "Add") {
                    model.act(f.pkg, Client(f.pkg, f.user, "", false).name, "Add") { Native.addAccount(f.user, f.userId, f.pkg) }
                }
            }
        }
    }
}

// ---- a card ----------------------------------------------------------------

/** The opened client's screen, or why there is nothing to see. */
@Composable
internal fun Picture(model: AppModel, c: Client, modifier: Modifier) {
    val screen = Screens.all[c.pkg]
    // A client that runs shows its screen; a closed one gets the dark placeholder.
    val inside = c.open && !c.outside
    Box(modifier.aspectRatio(16f / 9f).clipToBounds().background(Style.skin.ground.fade), contentAlignment = Alignment.Center) {
        if (inside) Box(Modifier.fillMaxSize().still(c.pkg, fill = false))
        if (inside && screen != null) LiveView(c.pkg, screen, Modifier.fillMaxSize())
        Instead(model, c, model.pending[c.pkg], nothing = !inside, 72.dp)
    }
}

/** What there is when a client shows nothing, and what is being done to it. */
@Composable
private fun Instead(model: AppModel, c: Client, doing: String?, nothing: Boolean, logo: Dp) {
    if (doing != null) {
        Row(Modifier.face(ButtonFace, RADIUS_SM).padding(horizontal = 14.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Spinner(Fg2)
            Spacer(Modifier.width(8.dp))
            FitText(doing, Fg, META)
        }
    } else if (nothing) when {
        c.outside -> Text("On the phone’s own screen", color = Fg2, fontSize = META, lineHeight = 15.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 12.dp))
        c.isOpen -> Spinner(toneOf(c, model.running).color, 22.dp)
        else -> Logo(logo, ghost = Color.White.copy(alpha = 0.1f))
    }
}

/**
 * The last small picture of a client. A new one only draws this again, nothing is made or measured
 * anew. [fill]: all of the space, what sticks out is cut off; else pictures of another shape than
 * 16:9 are shown whole.
 */
private fun Modifier.still(pkg: String, fill: Boolean) = drawBehind {
    val p = Screens.pictures[pkg] ?: return@drawBehind
    val x = size.width / p.width
    val y = size.height / p.height
    val even = if (fill) maxOf(x, y) else minOf(x, y)
    val squeeze = !fill && wide(p.width, p.height)
    val w = (p.width * if (squeeze) x else even).roundToInt()
    val h = (p.height * if (squeeze) y else even).roundToInt()
    clipRect {
        drawImage(p, dstOffset = IntOffset((size.width.roundToInt() - w) / 2, (size.height.roundToInt() - h) / 2), dstSize = IntSize(w, h), filterQuality = FilterQuality.Low)
    }
}

/** Dark behind the words at the top and the buttons at the bottom, or at one side. */
private fun Modifier.fades(dark: Color, buttons: CardButtons, strength: Float, less: Dp, sideW: Dp) = drawWithCache {
    fun a(alpha: Float) = dark.copy(alpha = alpha * strength)
    val high = 64.dp.toPx()
    val top = Brush.verticalGradient(0f to a(0.72f), 0.55f to a(0.5f), 1f to a(0f), endY = high)
    val low = if (buttons == CardButtons.Bottom) (104.dp - less).toPx() else 34.dp.toPx()
    val from = size.height - low
    val bottom = if (buttons == CardButtons.Bottom) Brush.verticalGradient(0f to a(0f), 0.26f to a(0.65f), 0.52f to a(0.9f), 1f to a(1f), startY = from, endY = size.height)
    else Brush.verticalGradient(0f to a(0f), 1f to a(0.8f), startY = from, endY = size.height)
    val beside = (sideW + 36.dp).toPx()
    val left = buttons == CardButtons.Left
    val side = Brush.horizontalGradient(0f to a(0.92f), 0.75f to a(0.8f), 1f to a(0f), startX = if (left) 0f else size.width, endX = if (left) beside else size.width - beside)
    onDrawBehind {
        drawRect(top, size = size.copy(height = high))
        drawRect(bottom, Offset(0f, from), size.copy(height = low))
        if (buttons != CardButtons.Bottom) drawRect(side, Offset(if (left) 0f else size.width - beside, 0f), size.copy(width = beside))
    }
}

/** A countdown along the lower edge of a picture: it drains. Only its drawing follows the clock. */
@Composable
internal fun CountdownBar(model: AppModel, look: Look, modifier: Modifier) {
    val timer = look.timer ?: return
    if (!model.showBar) return
    val color = look.line
    val smooth = Style.skin.motion
    fun left(t: TimerBase, at: Long) = if (t.full > 0) ((t.secs - (at - t.at) / 1000f) / t.full).coerceIn(0f, 1f) else 1f
    val shown = remember(timer.kind) { mutableFloatStateOf(left(timer, SystemClock.elapsedRealtime())) }
    LaunchedEffect(timer, smooth) {
        while (true) {
            val to = left(timer, SystemClock.elapsedRealtime())
            val off = to - shown.floatValue
            // A corrected or new time is caught up with in a few steps instead of a jump.
            shown.floatValue = if (!smooth || abs(off) < 0.01f) to else shown.floatValue + off * 0.2f
            if (timer.full <= 0 || (to <= 0f && shown.floatValue <= 0f)) break
            // Comes with the next frame, so nothing runs while Monke is not on screen.
            withFrameNanos {}
            delay(if (!smooth) 1000L else if (abs(off) < 0.01f) 50L else 16L)
        }
    }
    // Two layers: the running part only slides, so nothing of the card is drawn again for it.
    Box(modifier.fillMaxWidth().height(3.dp).clipToBounds().background(color.copy(alpha = 0.27f))) {
        Box(Modifier.fillMaxSize().graphicsLayer { translationX = size.width * (shown.floatValue - 1f) }.background(color))
    }
}

/** The client's picture fills the card; words are on its top, every button on its lower part. */
@Composable
private fun ClientCard(model: AppModel, c: Client, modifier: Modifier, open: () -> Unit) {
    val look = model.watch(c) { lookOf(c) }
    // What is closed on purpose sits back. Its light gets weaker and not the words, so they stay readable.
    val back = model.dimClosed && !c.isOpen && look.tone == Tone.Idle
    val skin = Style.skin
    val doing = model.pending[c.pkg]
    val round = RADIUS_CARD
    val shown = model.showPictures && c.open && !c.outside
    // Not the picture itself, only whether there is one.
    val has by remember(c.pkg) { derivedStateOf { Screens.pictures.containsKey(c.pkg) } }
    val capturePaused = RenderAdapter.reduced[c.pkg] == true
    val pictured = shown && has && !capturePaused
    val side = skin.buttons != CardButtons.Bottom
    val row = oneRow(skin, actionsOf(model, c, false).size)
    val buttonsW = if (skin.words == CardWords.Icons) 44.dp else 100.dp
    Box(
        // Its own layer: a new picture or a turning spinner draws this card again, not the page.
        modifier.fillMaxWidth().graphicsLayer()
            .press(skin.ground.card, round, enabled = c.open && !c.outside, label = "Open client ${c.letter} large", onClick = open)
            .clip(RoundedCornerShape(round)).glow(look.tone.color.copy(alpha = if (back) 0.5f else 1f), round)
            .then(if (pictured) Modifier.still(c.pkg, fill = true).fades(skin.ground.fade, skin.buttons, skin.shade / 100f, if (row) ROW else 0.dp, buttonsW) else Modifier),
    ) {
        val aside = when (skin.buttons) {
            CardButtons.Bottom -> Modifier
            CardButtons.Left -> Modifier.padding(start = buttonsW + 8.dp)
            CardButtons.Right -> Modifier.padding(end = buttonsW + 8.dp)
        }
        if (model.showPictures) Box(Modifier.fillMaxSize().then(aside).padding(top = 48.dp, bottom = if (side) 30.dp else if (row) 92.dp - ROW else 92.dp), contentAlignment = Alignment.Center) {
            if (capturePaused && doing == null) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Logo(40.dp, ghost = Color.White.copy(alpha = 0.08f))
                    FitText("Card preview paused", Fg3, MICRO)
                }
            } else Instead(model, c, doing, nothing = !pictured, 50.dp)
        }
        Row(Modifier.then(aside).padding(start = 10.dp, end = 10.dp, top = 10.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Badge(c.letter, look.tone, 34.dp)
            Column(Modifier.weight(1f)) {
                FitText(c.name, Fg, BODY, fontWeight = FontWeight.Bold, lineHeight = 17.sp, shadow = SHADOW)
                ClientResourceInfo(c.pkg, SHADOW)
                RenderAdapterInfo(model, c.pkg, SHADOW)
                Row(horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) {
                    Timed(model, look.word, look.wordTimer, look.tone.word, META, FontWeight.SemiBold, SHADOW)
                    if (!side) {
                        TimeLine(model, c.pkg, MICRO, Fg, SHADOW)
                        if (look.explains) More(model, look, MICRO, Fg, SHADOW)
                    }
                }
                // Beside the buttons there is no room for all of it in one line.
                if (side) {
                    TimeLine(model, c.pkg, MICRO, Fg, SHADOW)
                    if (look.explains) More(model, look, MICRO, Fg, SHADOW)
                }
            }
        }
        Column(Modifier.align(Alignment.BottomStart).then(aside).padding(start = 10.dp, end = 10.dp, bottom = 11.dp)) {
            Row(Modifier.fillMaxWidth().padding(start = 2.dp, end = 3.dp, bottom = if (side) 0.dp else 5.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f).padding(end = 8.dp)) {
                    if (!look.explains) More(model, look, MICRO, if (look.moreColor == Fg3) Fg else look.moreColor, SHADOW)
                }
                if (skin.appNames) FitText(appName(c.pkg), Fg, MICRO, fontWeight = FontWeight.SemiBold, lineHeight = 14.sp, shadow = SHADOW)
            }
            if (!side) Actions(model, c, MICRO, height = 28.dp, gap = 5.dp, columns = if (skin.words == CardWords.Icons) 6 else 3, face = GlassFace, words = skin.words)
        }
        if (side) Box(
            Modifier.align(if (skin.buttons == CardButtons.Left) Alignment.CenterStart else Alignment.CenterEnd).padding(horizontal = 10.dp).width(buttonsW - 2.dp),
        ) { Actions(model, c, MICRO, height = if (model.showPictures) 26.dp else 20.dp, gap = if (model.showPictures) 4.dp else 2.dp, face = GlassFace, words = skin.words) }
        CountdownBar(model, look, Modifier.align(Alignment.BottomStart))
    }
}

/** package -> name, for as long as Monke runs. Main thread. */
private val appNames = HashMap<String, String>()

/** The client's app as the phone calls it, like "Astral [A]"; its package if it has no name. */
@Composable
internal fun appName(pkg: String): String {
    val apps = LocalContext.current.packageManager
    // Reads the app's own file, so not on the screen's thread, and only once.
    var label by remember(pkg) { mutableStateOf(appNames[pkg].orEmpty()) }
    LaunchedEffect(pkg) {
        if (label.isEmpty()) label = withContext(Dispatchers.IO) {
            runCatching { apps.getApplicationInfo(pkg, 0).loadLabel(apps).toString().trim() }.getOrDefault("")
        }.ifEmpty { pkg }.also { appNames[pkg] = it }
    }
    return label
}

// ---- words about a client, each redrawn on its own --------------------------

/** The state's word in its colour. */
@Composable
internal fun State(model: AppModel, look: Look) = Timed(model, look.word, look.wordTimer, look.tone.word, META, FontWeight.SemiBold)

/** What else there is to say, if anything. */
@Composable
internal fun ClientResourceInfo(pkg: String, shadow: Shadow? = null) {
    val usage = ClientResources.clients[pkg] ?: return
    if (usage.processes == 0 && usage.available) return
    if (!usage.available) {
        FitText("Stats: ${usage.reason.ifEmpty { "process access unavailable" }}", Fg2, MICRO, lineHeight = 14.sp, shadow = shadow)
        return
    }
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        val ramDetail = if (usage.rssMiB >= 1024) String.format(java.util.Locale.ROOT, "%.1f GB", usage.rssMiB / 1024.0) else "${usage.rssMiB} MB"
        ResourceMeter("RAM", usage.ramPct, precise = true, detail = ramDetail)
        ResourceMeter("CPU", usage.cpuPct, precise = true)
    }
}

@Composable
internal fun RenderAdapterInfo(model: AppModel, pkg: String, shadow: Shadow? = null) {
    if (!BuildConfig.RENDER_ADAPTER_PROTOTYPE) return
    val report = RenderAdapter.reports[pkg]
    val fresh = report != null && freshHeadless(report, maxOf(model.now, SystemClock.elapsedRealtime()))
    val label = when {
        !RenderAdapter.enabled -> "Headless off"
        report == null -> "Headless idle"
        !fresh -> "Headless status stale"
        else -> report.label
    }
    val color = when {
        !RenderAdapter.enabled || report == null -> Fg3
        !fresh -> Warn
        report.phase == HeadlessPhase.Active -> Ok
        report.phase == HeadlessPhase.Normal -> Info
        else -> Warn
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        Dot(color, 6.dp)
        FitText(label, color, MICRO, lineHeight = 14.sp, fontWeight = FontWeight.SemiBold, shadow = shadow)
    }
    if (RenderAdapter.enabled && report != null) {
        val detail = if (fresh) report.detail else "Waiting for fresh adapter counters"
        if (detail.isNotEmpty()) FitText(detail, Fg2, MICRO, lineHeight = 14.sp, shadow = shadow)
    }
}

@Composable
internal fun More(model: AppModel, look: Look, fontSize: TextUnit, color: Color = look.moreColor, shadow: Shadow? = null) {
    if (look.more.isNotEmpty()) Timed(model, look.more, look.moreTimer, color, fontSize, if (shadow != null) FontWeight.SemiBold else null, shadow)
}

@Composable
private fun Timed(model: AppModel, text: String, timer: TimerBase?, color: Color, fontSize: TextUnit, weight: FontWeight? = null, shadow: Shadow? = null) {
    FitText(
        if (timer == null) text else "$text, ${model.secondsLeft(timer)}s left",
        color, fontSize, fontWeight = weight, lineHeight = if (fontSize == MICRO) 14.sp else 15.sp, shadow = shadow,
    )
}

/** Time in game and what the game runs at. */
@Composable
internal fun TimeLine(model: AppModel, pkg: String, fontSize: TextUnit, color: Color = Fg3, shadow: Shadow? = null) {
    val skin = Style.skin
    val (time, fps) = model.watch(pkg, skin) {
        accounts.find { it.pkg == pkg }?.let { (if (skin.time) shortTime(it.uptime) else "") to if (it.open && skin.fps) it.fps else 0 } ?: ("" to 0)
    }
    if (time.isEmpty() && fps <= 0) return
    val height = if (fontSize == MICRO) 14.sp else 15.sp
    Row {
        if (time.isNotEmpty()) FitText(if (fps > 0) "$time, " else time, color, fontSize, lineHeight = height, shadow = shadow)
        if (fps > 0) {
            // A capped client is fine when it reaches its cap.
            val good = if (model.fpsCap > 0) minOf(24, model.fpsCap * 4 / 5) else 24
            FitText("$fps fps", if (fps >= good) Ok else if (fps >= good / 2) Warn else Err, fontSize, fontWeight = FontWeight.SemiBold, lineHeight = height, shadow = shadow)
        }
    }
}
