package com.monke.tool

import androidx.compose.foundation.Image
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
) {
    val timer: TimerBase? get() = wordTimer ?: moreTimer
    val line: Color get() = if (tone != Tone.Bad && moreColor == Warn) Warn else tone.color
}

/** [live]: for the opened client, which always has a picture. */
internal fun AppModel.lookOf(c: Client, live: Boolean = false): Look {
    val tone = toneOf(c, running)
    val a = accounts.find { it.pkg == c.pkg } ?: return when {
        !c.open -> Look("Closed", tone, "Nobody is signed in")
        live || showPictures -> Look("Not signed in", tone, "Tap the picture to sign in")
        else -> Look("Not signed in", tone, "Tap ${c.letter} to sign in")
    }
    val timer = timerBases[a.user]
    val execMissing = execCheck && a.exec.isNotEmpty() && a.exec != "loaded"
    val forExec = timer?.kind == "exec"
    val word = when {
        timer != null && !forExec -> a.status
        !c.open && a.status == "Idle" -> "Closed by you"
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
        execCheck && a.exec == "loaded" -> "Executor loaded" to Fg3
        else -> "" to Fg3
    }
    return Look(word, tone, more, color, timer.takeIf { !forExec }, timer.takeIf { forExec && execMissing && !c.outside })
}

// ---- actions ---------------------------------------------------------------

/** [ask]: the first tap turns the button into [asks]. */
private class Action(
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
        Action("Recheck", Ico.Check) { Native.checkAccount(user) },
        Action("Log out", Ico.LogOut, ask = true, danger = true) { Native.logoutAccount(user) },
        Action("Delete", Ico.Trash, ask = true, danger = true) { Native.deleteAccount(user) },
    )
}

/** All buttons of a client, below each other or in a grid. */
@Composable
internal fun Actions(model: AppModel, c: Client, fontSize: TextUnit, height: Dp, gap: Dp, columns: Int = 1) {
    val (armed, confirm) = rememberConfirm()
    val doing = model.pending[c.pkg]
    val buttons = actionsOf(c).map<Action, @Composable (Modifier) -> Unit> { a ->
        { m ->
            // The second tap counts only for the same client, with the same meaning.
            val key = c.pkg + a.label + a.asks
            val sure = armed == key
            val busy = doing == a.label
            GroupButton(
                if (sure) a.asks else a.label, a.icon, fontSize, m.height(height),
                if (a.danger || sure) Err else Fg, busy || doing == null && a.enabled, busy,
                start = columns == 1, main = a.main,
            ) { if (!a.ask || confirm(key)) model.act(c.pkg, c.name, a.label, a.call) }
        }
    }
    Grid(columns, buttons, gap)
}

// ---- the page --------------------------------------------------------------

private val CARD_GAP = 9.dp

@Composable
internal fun ClientsPage(model: AppModel, open: (String) -> Unit) {
    // The fps change all the time; TimeLine reads them itself.
    val first = Style.skin.troubleFirst
    val clients = model.watch(first) {
        val all = clients.map { it.copy(fps = 0) }
        if (first) all.sortedBy { if (toneOf(it, running) == Tone.Bad) 0 else 1 } else all
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Head(model)
        Spacer(Modifier.height(9.dp))
        Problems(model)
        Found(model)
        if (clients.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("No Roblox client found on this phone. Install Roblox or a clone of it, then scan the phone.", color = Fg2, fontSize = BODY, lineHeight = 18.sp)
                Spacer(Modifier.height(12.dp))
                PrimaryButton(if (model.scanning) "Scanning…" else "Scan phone", Ico.Scan, danger = false, busy = model.scanning) { model.scan() }
            }
        } else {
            val compact = LocalWidthClass.current == WidthClass.Compact
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val wanted = Style.skin.columns
                val columns = when {
                    // Never so many that a card has no room for its picture.
                    wanted > 0 -> minOf(wanted, ((maxWidth + CARD_GAP) / (200.dp + CARD_GAP)).toInt().coerceAtLeast(1))
                    compact -> 1
                    clients.size >= 5 && maxWidth >= 280.dp * 3 + CARD_GAP * 2 -> 3
                    else -> 2
                }
                // Two rows of two fit on a landscape phone only with a smaller picture.
                val picture = if (wanted == 0 && columns == 2 && clients.size > 2) 176.dp else Dp.Infinity
                val beside = columns == 1 && !compact
                val cards = clients.map<Client, @Composable (Modifier) -> Unit> { c ->
                    { m -> key(c.pkg) { ClientCard(model, c, picture, beside, m) { open(c.pkg) } } }
                }
                Grid(columns, cards, CARD_GAP)
            }
        }
        Spacer(Modifier.height(8.dp))
    }
}

/** How many are in the game, and what to know or do about it. */
private fun AppModel.headline(): Pair<String, String> {
    val total = accounts.size
    if (total == 0) return "No accounts yet" to "Sign in to Roblox in a client and Monke adds it here."
    val inGame = accounts.count { toneOf(it.status, running) == Tone.Ok }
    return "$inGame of $total in game" to when {
        !running -> "Monitoring is off"
        stat.rejoins == 0 -> "No rejoins yet"
        else -> "${stat.rejoins} ${if (stat.rejoins == 1) "rejoin" else "rejoins"} since the start"
    }
}

@Composable
private fun Head(model: AppModel) {
    val wc = LocalWidthClass.current
    val buttons = allActions(model)
    if (wc == WidthClass.Expanded) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Headline(model, Modifier.weight(1f).padding(end = 12.dp))
            // A fixed width: "Sure?" must not move the buttons under the finger.
            Box(Modifier.width(469.dp)) { Grid(4, buttons, 7.dp) }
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
        Grid(if (wc == WidthClass.Compact) 2 else 4, buttons, 7.dp)
    }
}

@Composable
private fun Headline(model: AppModel, modifier: Modifier) {
    val (title, sub) = model.watch { headline() }
    Column(modifier) {
        FitText(title, Fg, PAGE, fontWeight = FontWeight.Bold, lineHeight = 26.sp)
        Text(sub, color = Fg3, fontSize = META, lineHeight = 15.sp)
    }
}

/** The buttons for all clients, for the caller to arrange. */
@Composable
private fun allActions(model: AppModel): List<@Composable (Modifier) -> Unit> {
    val doing = model.pending[AppModel.ALL]
    val (armed, confirm) = rememberConfirm()
    fun button(label: String, icon: Ico, on: Boolean, color: Color = Fg, ask: Boolean = false, call: () -> String): @Composable (Modifier) -> Unit = { m ->
        val busy = doing == label
        GroupButton(if (armed == label) "Sure?" else label, icon, BODY, m.height(34.dp), if (armed == label) Err else color, busy || doing == null && on, busy) {
            if (!ask || confirm(label)) model.actAll(label, call)
        }
    }
    return listOf(
        // "Open all" leaves locked accounts out.
        button("Open all", Ico.Play, model.watch { clients.any { !it.isOpen && it.mode != ClientMode.Blocked } }) { Native.openAllClients(false) },
        button("Close all", Ico.X, model.watch { clients.any { it.isOpen } }, ask = true) { Native.closeAllClients() },
        { m -> GroupButton("Scan phone", Ico.Scan, BODY, m.height(34.dp), busy = model.scanning) { model.scan() } },
        button("Log out all", Ico.LogOut, model.watch { accounts.isNotEmpty() }, Err, ask = true) { Native.logoutAllAccounts() },
    )
}

@Composable
private fun Problems(model: AppModel) {
    val ctx = LocalContext.current
    val below = Modifier.padding(bottom = CARD_GAP)
    if (model.watch { lastError.isNotEmpty() && !running }) Banner(Err, "Monitoring did not start", model.lastError, modifier = below)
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
                    FitText(f.user, Fg, BODY, fontWeight = FontWeight.SemiBold, lineHeight = 17.sp)
                    FitText(f.pkg, Fg3, MICRO, lineHeight = 14.sp)
                }
                GhostButton("Add", Ico.Plus, busy = model.pending[f.pkg] == "Add") {
                    model.act(f.pkg, f.user, "Add") { Native.addAccount(f.user, f.userId, f.pkg) }
                }
            }
        }
    }
}

// ---- a card ----------------------------------------------------------------

/** What the client shows, or why there is nothing to see. [live] can be used, too. */
@Composable
internal fun Picture(model: AppModel, c: Client, modifier: Modifier, live: Boolean = false) {
    val screen = Screens.all[c.pkg]
    val doing = model.pending[c.pkg]
    val still = Screens.pictures[c.pkg]
    // A client that runs shows its screen; a closed one gets the dark placeholder.
    val inside = c.open && !c.outside
    Box(modifier.aspectRatio(16f / 9f).clipToBounds().background(Night), contentAlignment = Alignment.Center) {
        if (inside && still != null) Image(still, null, Modifier.fillMaxSize(), contentScale = if (wide(still.width, still.height)) ContentScale.FillBounds else ContentScale.Fit)
        if (inside && live && screen != null) LiveView(c.pkg, screen, Modifier.fillMaxSize())
        if (doing == null && (!inside || still == null && !live)) when {
            c.outside -> Text("On the phone’s own screen", color = Fg3, fontSize = META, lineHeight = 15.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 12.dp))
            c.isOpen -> Spinner(Fg3, 22.dp)
            else -> Icon(Ico.Picture, Raised, 28.dp)
        }
        if (doing != null) {
            Row(
                Modifier.background(Chrome, RoundedCornerShape(RADIUS_SM)).padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Spinner(Fg2)
                Spacer(Modifier.width(8.dp))
                FitText(doing, Fg, META)
            }
        }
    }
}

/** A countdown along the lower edge of a picture: it drains. Only its drawing follows the clock. */
@Composable
internal fun CountdownBar(model: AppModel, look: Look, modifier: Modifier) {
    val timer = look.timer ?: return
    if (!model.showBar) return
    val color = look.line
    Box(modifier.fillMaxWidth().height(3.dp).drawBehind {
        val left = if (timer.full > 0) (model.secondsLeft(timer) / timer.full.toFloat()).coerceIn(0f, 1f) else 1f
        drawRect(color.copy(alpha = 0.27f))
        drawRect(color, size = size.copy(width = size.width * left))
    })
}

/** Picture and words on one side, every button on the other. */
@Composable
private fun ClientCard(model: AppModel, c: Client, pictureMax: Dp, beside: Boolean, modifier: Modifier, open: () -> Unit) {
    val look = model.watch(c) { lookOf(c) }
    // Only what is closed on purpose sits back. The panel gets darker and not the words, so they stay readable.
    val back = model.dimClosed && !c.isOpen && look.tone == Tone.Idle
    val canOpen = c.open && !c.outside
    val label = "Open client ${c.letter} large"
    Row(
        // As high as six buttons, so all cards of a row are equal.
        modifier.clip(RoundedCornerShape(RADIUS)).background(if (back) Panel.copy(alpha = Panel.alpha * 0.63f) else Panel).padding(9.dp).heightIn(min = 176.dp),
    ) {
        val left = Style.skin.buttonsLeft
        val buttons = @Composable { Box(Modifier.width(98.dp)) { Actions(model, c, MICRO, height = 26.dp, gap = 4.dp) } }
        if (left) {
            buttons()
            Spacer(Modifier.width(8.dp))
        }
        val picture = @Composable { size: Modifier ->
            if (model.showPictures) {
                Box(
                    size
                        .press(Night, radius = RADIUS_XS, enabled = canOpen, label = label, onClick = open).clip(RoundedCornerShape(RADIUS_XS)),
                ) {
                    Picture(model, c, Modifier.fillMaxWidth())
                    Box(
                        Modifier.padding(5.dp).size(19.dp).background(Night.copy(alpha = 0.8f), RoundedCornerShape(6.dp)),
                        contentAlignment = Alignment.Center,
                    ) { Text(c.letter, color = Fg, fontSize = META, lineHeight = 14.sp, fontWeight = FontWeight.Bold) }
                    CountdownBar(model, look, Modifier.align(Alignment.BottomStart))
                }
            } else {
                Box(Modifier.size(34.dp).press(Raised, enabled = canOpen, label = label, onClick = open), contentAlignment = Alignment.Center) {
                    Text(c.letter, color = if (canOpen) Fg else Fg3, fontSize = SUBTITLE, fontWeight = FontWeight.Bold)
                }
            }
        }
        val words = @Composable {
            FitText(c.name, if (back || c.user == null) Fg2 else Fg, BODY, fontWeight = FontWeight.Bold, lineHeight = 16.sp)
            State(model, look)
            TimeLine(model, c.pkg, MICRO)
            More(model, look, MICRO)
            if (Style.skin.appNames) {
                Spacer(Modifier.height(2.dp))
                AppName(c.pkg)
            }
        }
        if (beside) {
            picture(Modifier.weight(1f))
            Column(Modifier.weight(1f).padding(horizontal = 14.dp)) { words() }
        } else {
            Column(Modifier.weight(1f)) {
                picture(Modifier.widthIn(max = pictureMax).fillMaxWidth())
                Spacer(Modifier.height(4.dp))
                words()
            }
        }
        if (!left) {
            Spacer(Modifier.width(8.dp))
            buttons()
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
    if (name.isNotEmpty() && name != pkg) FitText(name, Fg2, MICRO, fontWeight = FontWeight.SemiBold, lineHeight = 13.sp)
    FitText(pkg, Fg3, MICRO, lineHeight = 13.sp)
}

// ---- words about a client, each redrawn on its own --------------------------

/** The state's dot and word in its colour. */
@Composable
internal fun State(model: AppModel, look: Look) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Dot(look.tone.color)
        Spacer(Modifier.width(6.dp))
        Timed(model, look.word, look.wordTimer, look.tone.color, META, FontWeight.SemiBold)
    }
}

/** What else there is to say, if anything. */
@Composable
internal fun More(model: AppModel, look: Look, fontSize: TextUnit) {
    if (look.more.isNotEmpty()) Timed(model, look.more, look.moreTimer, look.moreColor, fontSize)
}

@Composable
private fun Timed(model: AppModel, text: String, timer: TimerBase?, color: Color, fontSize: TextUnit, weight: FontWeight? = null) {
    FitText(
        if (timer == null) text else "$text, ${model.secondsLeft(timer)}s left",
        color, fontSize, fontWeight = weight, lineHeight = if (fontSize == MICRO) 13.sp else 14.sp,
    )
}

/** Time in game and what the game runs at. */
@Composable
internal fun TimeLine(model: AppModel, pkg: String, fontSize: TextUnit) {
    val a = model.accounts.find { it.pkg == pkg } ?: return
    val time = shortTime(a.uptime)
    val fps = if (a.open) a.fps else 0
    if (time.isEmpty() && fps <= 0) return
    val height = if (fontSize == MICRO) 13.sp else 14.sp
    Row {
        if (time.isNotEmpty()) FitText(if (fps > 0) "$time, " else time, Fg3, fontSize, lineHeight = height)
        if (fps > 0) {
            // A capped client is fine when it reaches its cap.
            val good = if (model.fpsCap > 0) minOf(24, model.fpsCap * 4 / 5) else 24
            FitText("$fps fps", if (fps >= good) Ok else if (fps >= good / 2) Warn else Err, fontSize, fontWeight = FontWeight.Medium, lineHeight = height)
        }
    }
}
