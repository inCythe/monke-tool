package com.monke.tool

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The countdown the engine runs for an account, and whether its executor is up. */
internal class Timing(val secs: Int?, val full: Int, val forExec: Boolean, val execMissing: Boolean) {
    /** How much of the countdown is left, 1 without one. */
    val left: Float get() = if (secs == null || full <= 0) 1f else (secs / full.toFloat()).coerceIn(0f, 1f)
}

internal fun AppModel.timingOf(a: Acc): Timing {
    val base = timerBases[a.user]
    val parsed = parseTimer(a.timer)
    return Timing(
        secs = base?.let { (it.secs - ((now - it.at) / 1000L).toInt()).coerceAtLeast(0) } ?: parsed?.second,
        full = base?.full ?: parsed?.second ?: 0,
        forExec = (base?.kind ?: parsed?.first) == "exec",
        execMissing = execCheck && a.exec.isNotEmpty() && a.exec != "loaded",
    )
}

/** "1h 02m 03s" without the seconds. */
private fun shortTime(t: String) = if ('h' in t) t.substringBeforeLast(' ') else t

private fun loadColor(pct: Int): Color = when {
    pct >= 90 -> Err
    pct >= 75 -> Warn
    else -> Ok
}

/** A closed client that "Open all" would open; it leaves locked accounts out. */
private val AppModel.canOpenAny: Boolean get() = clients.any { !it.isOpen && it.mode != ClientMode.Blocked }

/** What a card and the window say about a client. */
internal class Look(
    val word: String, val tone: Tone,
    /** Time in game. */
    val time: String = "",
    val more: String = "", val moreColor: Color = Fg3,
    /** See [Timing.left]. */
    val left: Float = 1f,
    /** [word] holds a countdown. */
    val waiting: Boolean = false,
) {
    val bad: Boolean get() = tone == Tone.Bad
    val line: Color get() = if (!bad && moreColor == Warn) Warn else tone.color
    val wordColor: Color get() = if (tone == Tone.Idle) Fg3 else tone.color
    val icon: Ico get() = when (tone) {
        Tone.Ok -> Ico.Gamepad
        Tone.Move -> Ico.Rocket
        Tone.Bad -> Ico.Alert
        Tone.Idle -> Ico.Power
    }
    /** The glowing edge of a card: the state's own colour, at full strength. */
    val edge: Color? get() = when (tone) {
        Tone.Ok -> Ok
        Tone.Move -> Info
        Tone.Bad -> Err
        Tone.Idle -> null
    }
}

internal fun AppModel.lookOf(c: Client): Look {
    val tone = toneOf(c, running)
    val a = accounts.find { it.pkg == c.pkg }
        ?: return if (c.open) Look("Not signed in", tone, more = "Tap the picture to sign in") else Look("Closed", tone, more = "Nobody is signed in")
    val t = timingOf(a)
    val waiting = t.secs != null && !t.forExec
    val word = when {
        waiting -> "${a.status}, ${t.secs}s left"
        !c.open && a.status == "Idle" -> "Closed by you"
        !c.open && a.status == "Offline" && !running -> "Closed"
        else -> a.status
    }
    val (more, color) = when {
        c.outside -> "Not inside Monke, open it again" to Warn
        t.execMissing -> (if (t.secs != null && t.forExec) "Executor not loaded, ${t.secs}s left" else "Executor not loaded") to Warn
        a.status == "Login expired" -> "Sign in again" to Err
        a.status == "Locked" -> "Roblox locked this account" to Err
        a.status == "Banned" -> "Banned from this game" to Err
        tone == Tone.Bad && running -> "Monke starts it again" to Err
        execCheck && a.exec == "loaded" -> "Executor loaded" to Fg3
        else -> "" to Fg3
    }
    return Look(word, tone, shortTime(a.uptime), more, color, if (waiting || t.execMissing) t.left else 1f, waiting)
}

// ---- actions ---------------------------------------------------------------

/** [ask]: the first tap turns the button into [asks]. */
internal class Action(
    val label: String, val icon: Ico, val ask: Boolean = false, val danger: Boolean = false,
    val enabled: Boolean = true, val main: Boolean = false, val asks: String = "Sure?", val call: () -> String,
)

/** Every action of a client, always all of them and in the same places. */
private fun actionsOf(c: Client): List<Action> {
    val user = c.user ?: return listOf(
        Action("Open", Ico.Play, enabled = !c.isOpen, main = true) { Native.openClient(c.pkg) },
        Action("Restart", Ico.Rotate, enabled = c.isOpen) { Native.openClient(c.pkg) },
        Action("Close", Ico.X, enabled = c.isOpen) { Native.closeClient(c.pkg) },
        // Without an account to take off the list, it is the app that goes.
        Action("Delete", Ico.Trash, ask = true, danger = true, asks = "Uninstall?") { Native.uninstallClient(c.pkg) },
    )
    return listOf(
        Action(if (c.isOpen) c.joinLabel else "Join", Ico.Rotate, enabled = c.mode != ClientMode.Blocked, main = true) { Native.rejoinAccount(user) },
        if (c.isOpen) Action("Close", Ico.X) { Native.stopAccount(user) } else Action("Open", Ico.Play) { Native.openAccount(user) },
        Action("Kill", Ico.Skull, ask = true, danger = true, enabled = c.isOpen) { Native.killAccount(user) },
        Action("Recheck", Ico.Refresh) { Native.checkAccount(user) },
        Action("Log out", Ico.LogOut, ask = true, danger = true) { Native.logoutAccount(user) },
        Action("Delete", Ico.Trash, ask = true, danger = true) { Native.deleteAccount(user) },
    )
}

@Composable
private fun ActionButton(model: AppModel, c: Client, a: Action, confirm: Pair<String?, (String) -> Boolean>, fontSize: TextUnit, start: Boolean, modifier: Modifier) {
    // The second tap counts only for the same client, with the same meaning.
    val key = c.pkg + a.label + a.asks
    val armed = confirm.first == key
    GroupButton(
        if (armed) a.asks else a.label, a.icon, fontSize, modifier,
        if (a.danger || armed) Err else Fg, model.pending[c.pkg] == null && a.enabled,
        start = start, main = a.main && !armed,
    ) { if (!a.ask || confirm.second(key)) model.act(c.pkg, c.name, a.label, a.call) }
}

/** All buttons of a client below each other, beside its picture. */
@Composable
internal fun ActionColumn(
    model: AppModel, c: Client, modifier: Modifier,
    fontSize: TextUnit = MICRO, height: Dp = 24.dp,
) {
    val confirm = rememberConfirm()
    Column(modifier, verticalArrangement = Arrangement.spacedBy(3.dp)) {
        actionsOf(c).forEach { a ->
            ActionButton(model, c, a, confirm, fontSize, true, Modifier.fillMaxWidth().height(height))
        }
    }
}

// ---- the page --------------------------------------------------------------

@Composable
internal fun ClientsPage(model: AppModel, open: (String) -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Head(model)
        Spacer(Modifier.height(8.dp))
        PageActions(model)
        Spacer(Modifier.height(10.dp))
        Problems(model)
        Found(model)
        val clients = model.clients
        if (clients.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("No Roblox client found on this phone. Install Roblox or a clone of it, then scan the phone.", color = Fg2, fontSize = BODY)
                Spacer(Modifier.height(12.dp))
                GhostButton(if (model.scanning) "Scanning…" else "Scan phone", Ico.Scan, busy = model.scanning) { model.scan() }
            }
        } else {
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                // Narrower than this the words beside the buttons have no room.
                val columns = ((maxWidth + 8.dp) / (330.dp + 8.dp)).toInt().coerceIn(1, 3)
                val cards = clients.map<Client, @Composable (Modifier) -> Unit> { c ->
                    { m -> key(c.pkg) { ClientCard(model, c, m) { open(c.pkg) } } }
                }
                Grid(columns, cards, 8.dp)
            }
        }
        Spacer(Modifier.height(8.dp))
    }
}

/** How many are in the game, and since when Monke looks after them. */
private fun AppModel.headline(): Pair<String, String> {
    val total = accounts.size
    val inGame = accounts.count { toneOf(it.status, running) == Tone.Ok }
    val since = "Monitoring for ${fmtSession(stat.uptimeSecs)}"
    return (if (total == 0) "No accounts yet" else "$inGame of $total in game") to when {
        total == 0 -> "Sign in to Roblox inside a client and Monke adds the account by itself"
        !running -> "Monitoring is off"
        stat.rejoins == 0 -> since
        else -> "$since, ${stat.rejoins} ${if (stat.rejoins == 1) "rejoin" else "rejoins"}"
    }
}

@Composable
private fun Head(model: AppModel) {
    val (title, sub) = model.headline()
    // One line: answer, since when, then the phone's three numbers.
    Row(Modifier.fillMaxWidth().heightIn(min = 30.dp), verticalAlignment = Alignment.CenterVertically) {
        FitText(title, Fg, BODY, fontWeight = FontWeight.Bold, fontFamily = Display)
        Spacer(Modifier.width(9.dp))
        Box(Modifier.width(1.dp).height(13.dp).background(Line))
        Spacer(Modifier.width(9.dp))
        FitText(sub, Fg3, MICRO, Modifier.weight(1f))
        Row(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            model.loads().forEach { (name, pct) -> Meter(name, pct, Modifier.width(84.dp)) }
        }
    }
}

@Composable
private fun StartButton(model: AppModel, modifier: Modifier) {
    val running = model.running
    PrimaryButton(
        text = when (model.transition) {
            true -> "Starting…"
            false -> "Stopping…"
            null -> if (running) "Stop monitoring" else "Start monitoring"
        },
        icon = if (running) Ico.Stop else Ico.Start,
        danger = running,
        busy = model.transition != null,
        modifier = modifier,
    ) { model.toggleMonitoring() }
}

/** The buttons for all clients, for the caller to arrange. */
@Composable
private fun allActions(model: AppModel, fontSize: TextUnit): List<@Composable (Modifier) -> Unit> {
    val doing = model.pending[AppModel.ALL]
    val (armed, confirm) = rememberConfirm()
    fun button(label: String, icon: Ico, on: Boolean, color: Color = Fg, ask: Boolean = false, call: () -> String): @Composable (Modifier) -> Unit = { m ->
        GroupButton(if (armed == label) "Sure?" else label, icon, fontSize, m, if (armed == label) Err else color, doing == null && on, doing == label) {
            if (!ask || confirm(label)) model.actAll(label, call)
        }
    }
    return listOf(
        button("Open all", Ico.Play, model.canOpenAny) { Native.openAllClients(false) },
        button("Close all", Ico.X, model.clients.any { it.isOpen }, ask = true) { Native.closeAllClients() },
        { m -> GroupButton("Scan phone", Ico.Scan, fontSize, m, busy = model.scanning) { model.scan() } },
        button("Log out all", Ico.LogOut, model.accounts.isNotEmpty(), Err, ask = true) { Native.logoutAllAccounts() },
    )
}

@Composable
private fun PageActions(model: AppModel) {
    val all = allActions(model, BODY)
    if (LocalWidthClass.current == WidthClass.Compact) {
        StartButton(model, Modifier.fillMaxWidth())
        Spacer(Modifier.height(8.dp))
        Grid(2, all.map { b -> { m -> b(m.height(36.dp)) } }, 8.dp)
    } else {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            StartButton(model, Modifier.weight(1.35f).height(38.dp))
            all.forEach { it(Modifier.weight(1f).height(38.dp)) }
        }
    }
}

@Composable
private fun Problems(model: AppModel) {
    val ctx = LocalContext.current
    AnimatedVisibility(model.lastError.isNotEmpty() && !model.running) {
        Banner(Err, "Monitoring did not start", model.lastError, modifier = Modifier.padding(bottom = 10.dp))
    }
    AnimatedVisibility(!model.rootOk) {
        Banner(
            Err, "Monke needs root access",
            "Without it Monke can’t launch clients or read their logs. Switch root on for this phone, allow Monke Tool in the root app if it has one, then try again.\n${model.rootMsg}",
            "Try again", Modifier.padding(bottom = 10.dp),
        ) { model.retryRoot() }
    }
    AnimatedVisibility(model.rootOk && Screens.problem.isNotEmpty()) {
        Banner(
            Err, "Clients can’t run inside Monke right now",
            "They open on the phone’s own screen instead. ${Screens.problem}",
            "Try again", Modifier.padding(bottom = 10.dp),
        ) { model.retryScreens() }
    }
    AnimatedVisibility(!model.overlayOk) {
        Banner(Warn, "Allow Monke to draw over other apps", "Needed to keep the phone in landscape.", "Open settings", Modifier.padding(bottom = 10.dp)) {
            val i = android.content.Intent(
                android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                android.net.Uri.parse("package:${ctx.packageName}"),
            ).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
            runCatching { ctx.startActivity(i) }
        }
    }
}

private fun AppModel.loads() = listOf("RAM" to (live.ramPct10 + 5) / 10, "CPU" to live.cpuPct, "Disk" to live.diskPct)

@Composable
private fun Meter(name: String, pct: Int, modifier: Modifier) {
    Column(modifier.padding(horizontal = 4.dp, vertical = 2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(name, color = Fg3, fontSize = MICRO)
            Spacer(Modifier.weight(1f))
            Text("$pct%", color = Fg, fontSize = MICRO, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.End)
        }
        Spacer(Modifier.height(3.dp))
        Box(Modifier.fillMaxWidth().height(3.dp).background(Surface4, RoundedCornerShape(2.dp))) {
            Box(Modifier.fillMaxWidth((pct / 100f).coerceIn(0f, 1f)).fillMaxHeight().background(loadColor(pct), RoundedCornerShape(2.dp)))
        }
    }
}

/** Accounts a scan found that Monke does not look after yet. */
@Composable
private fun Found(model: AppModel) {
    val known = model.accounts.map { it.pkg }.toSet()
    val new = model.found.filter { it.pkg !in known }
    if (new.isEmpty()) return
    Section("Found on this phone", "Not set up yet")
    Spacer(Modifier.height(8.dp))
    ListCard {
        new.forEachIndexed { i, f ->
            Row(
                Modifier.fillMaxWidth().padding(start = 14.dp, end = 10.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f).padding(end = 10.dp)) {
                    FitText(f.user, Fg, BODY, fontWeight = FontWeight.SemiBold)
                    FitText(f.pkg, Fg3, MICRO)
                }
                GhostButton("Add", Ico.Plus, busy = model.pending[f.pkg] == "Add") {
                    model.act(f.pkg, f.user, "Add") { Native.addAccount(f.user, f.userId, f.pkg) }
                }
            }
            if (i < new.lastIndex) Divider()
        }
    }
    Spacer(Modifier.height(12.dp))
}

// ---- a card ----------------------------------------------------------------

/** What the client shows, or why there is nothing to see. [live] can be used, too. */
@Composable
internal fun Picture(model: AppModel, c: Client, modifier: Modifier, live: Boolean = false) {
    val screen = Screens.all[c.pkg]
    val doing = model.pending[c.pkg]
    val still = Screens.pictures[c.pkg]
    // A client that is starting or has not joined yet shows the phone's own
    // home screen on its display; leave the card blank until it is in game.
    // A client that runs shows its screen; a closed one gets the dark placeholder.
    val inside = c.open && !c.outside
    Box(modifier.aspectRatio(16f / 9f).clipToBounds().background(Color.Black), contentAlignment = Alignment.Center) {
        if (inside && still != null) Image(still, null, Modifier.fillMaxSize(), contentScale = if (wide(still.width, still.height)) ContentScale.FillBounds else ContentScale.Fit)
        if (inside && live && screen != null) LiveView(c.pkg, screen, Modifier.fillMaxSize())
        if (doing == null && (!inside || still == null && !live)) when {
            c.outside -> Text("On the phone’s own screen", color = Fg3, fontSize = META, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 12.dp))
            c.isOpen -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Spinner(Fg3, 22.dp)
                Spacer(Modifier.height(5.dp))
                FitText(model.lookOf(c).word, Fg3, MICRO)
            }
            else -> Icon(Ico.Picture, LineStrong, 28.dp)
        }
        if (doing != null) {
            Row(
                Modifier.background(Surface1, RoundedCornerShape(RADIUS_SM)).padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Spinner(Fg2)
                Spacer(Modifier.width(8.dp))
                Text(doing, color = Fg, fontSize = META)
            }
        }
    }
}

/** The state's colour, full width; while a countdown runs it drains. */
@Composable
internal fun StateBar(look: Look) {
    val color = look.line
    val left = look.left
    Box(Modifier.fillMaxWidth().height(3.dp).drawBehind {
        drawRect(color.copy(alpha = 0.27f))
        drawRect(color, size = size.copy(width = size.width * left))
    })
}

private val CARD_PICTURE = 240.dp

/** Picture and words left, every button at the right. */
@Composable
private fun ClientCard(model: AppModel, c: Client, modifier: Modifier, open: () -> Unit) {
    val look = model.lookOf(c)
    Row(modifier.panel(look.edge).padding(9.dp)) {
        Column(Modifier.weight(1f)) {
            // The picture takes the whole column, up to a width that keeps the card short;
            // the countdown bar lives in the same box so the two line up.
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val w = minOf(maxWidth, CARD_PICTURE)
                Box(Modifier.width(w).height(w * 9f / 16f).clip(RoundedCornerShape(RADIUS_SM))) {
                    Picture(
                        model, c,
                        Modifier.clickable(enabled = c.open && !c.outside, role = Role.Button, onClick = open)
                            .semantics { contentDescription = "Open client ${c.letter} large" },
                    )
                    Box(
                        Modifier.padding(5.dp).size(19.dp).background(Ground.copy(alpha = 0.8f), RoundedCornerShape(6.dp)),
                        contentAlignment = Alignment.Center,
                    ) { Text(c.letter, color = Fg, fontSize = META, lineHeight = 14.sp, fontFamily = Display, fontWeight = FontWeight.Bold) }
                    look.edge?.let { e -> Box(Modifier.align(Alignment.TopEnd).padding(7.dp)) { Dot(e, 8.dp) } }
                    if (look.left < 1f) Box(Modifier.align(Alignment.BottomStart).matchParentSize(), contentAlignment = Alignment.BottomStart) { StateBar(look) }
                }
            }
            Spacer(Modifier.height(5.dp))
            // A countdown, or a state with nothing else to say, gets the second line.
            val below = look.waiting || look.time.isEmpty() && look.more.isEmpty()
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Ico.User, Fg2, 13.dp)
                Spacer(Modifier.width(6.dp))
                FitText(c.name, if (c.user == null) Fg2 else Fg, BODY, Modifier.weight(1f, fill = false), FontWeight.Bold)
                if (!below) {
                    Spacer(Modifier.width(9.dp))
                    State(look)
                }
            }
            Spacer(Modifier.height(2.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                val warn = look.moreColor == Warn || look.moreColor == Err
                if (below) State(look) else if (look.time.isNotEmpty()) {
                    Icon(Ico.Clock, Fg3, 12.dp)
                    Spacer(Modifier.width(5.dp))
                    FitText(if (warn) look.time else "${look.time} in game", Fg2, MICRO)
                }
                val fps = c.fps
                if (fps > 0 && c.open) {
                    if (below || look.time.isNotEmpty()) Spacer(Modifier.width(9.dp))
                    // A capped client is fine when it reaches its cap.
                    val good = if (model.fpsCap > 0) minOf(24, model.fpsCap * 4 / 5) else 24
                    FitText("$fps fps", if (fps >= good) Ok else if (fps >= good / 2) Warn else Err, MICRO, fontWeight = FontWeight.Medium)
                }
                if (look.more.isNotEmpty() && (!below || warn)) {
                    if (below || look.time.isNotEmpty()) Spacer(Modifier.width(9.dp))
                    if (warn) {
                        Icon(Ico.Alert, look.moreColor, 12.dp)
                        Spacer(Modifier.width(5.dp))
                    }
                    FitText(look.more, look.moreColor, MICRO, Modifier.weight(1f, fill = false), FontWeight.Medium)
                }
            }
        }
        Spacer(Modifier.width(8.dp))
        Column(Modifier.width(98.dp)) {
            ActionColumn(model, c, Modifier.fillMaxWidth())
            Spacer(Modifier.height(4.dp))
            AppName(c.pkg)
        }
    }
}

/** Which app the client is: its name on the phone, like "Astral [A]", and its package. */
@Composable
private fun AppName(pkg: String) {
    val apps = LocalContext.current.packageManager
    // Reads the app's own file, so not on the screen's thread.
    val name by produceState("", pkg) {
        value = withContext(Dispatchers.IO) {
            runCatching { apps.getApplicationInfo(pkg, 0).loadLabel(apps).toString().trim() }.getOrDefault("")
        }
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 3.dp)) {
        if (name.isNotEmpty() && name != pkg) FitText(name, Fg2, MICRO, fontWeight = FontWeight.SemiBold, lineHeight = 13.sp)
        FitText(pkg, Fg3, MICRO, lineHeight = 13.sp)
    }
}

/** The state's icon and word in its colour. */
@Composable
internal fun State(look: Look) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(look.icon, look.wordColor, 14.dp)
        Spacer(Modifier.width(5.dp))
        FitText(look.word, look.wordColor, META, fontWeight = FontWeight.SemiBold)
    }
}
