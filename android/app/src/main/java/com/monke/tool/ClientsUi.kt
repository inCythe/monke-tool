package com.monke.tool

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** The countdown the engine runs for an account, and whether its executor is up. */
internal class Timing(val secs: Int?, val forExec: Boolean, val execMissing: Boolean)

internal fun AppModel.timingOf(a: Acc): Timing {
    val base = timerBases[a.user]
    val parsed = parseTimer(a.timer)
    return Timing(
        secs = base?.let { (it.secs - ((now - it.at) / 1000L).toInt()).coerceAtLeast(0) } ?: parsed?.second,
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

/** The state of a client: a word, and a line under it that says more. */
internal class Look(val word: String, val more: String, val moreColor: Color, val tone: Tone) {
    /** The edge that makes a card stand out. */
    val edge: Color? = if (tone == Tone.Bad) Err else if (moreColor == Warn) Warn else null
}

internal fun AppModel.lookOf(c: Client): Look {
    val tone = toneOf(c, running)
    val a = accounts.find { it.pkg == c.pkg }
    if (a == null) {
        return Look(if (c.open) "Not signed in" else "Closed", if (c.open) "Sign in inside the client" else "Nobody is signed in", Fg3, tone)
    }
    val t = timingOf(a)
    val word = if (t.secs != null && !t.forExec) "${a.status}, ${t.secs}s left" else a.status
    return when {
        c.outside -> Look(word, "Not inside Monke, open it again", Warn, tone)
        t.execMissing -> Look(word, if (t.secs != null && t.forExec) "No executor, ${t.secs}s" else "Executor not loaded", Warn, tone)
        else -> Look(word, listOf(shortTime(a.uptime), if (execCheck && a.exec == "loaded") "executor loaded" else "").filter { it.isNotBlank() }.joinToString(", "), Fg3, tone)
    }
}

// ---- actions ---------------------------------------------------------------

internal class Action(val label: String, val icon: Ico, val ask: Boolean = false, val danger: Boolean = false, val call: () -> String)

/** What the buttons on a card do: at most two, and only what is possible now. */
internal fun mainActions(c: Client): List<Action> {
    val user = c.user ?: return if (c.isOpen) {
        listOf(Action("Restart", Ico.Rotate) { Native.openClient(c.pkg) }, Action("Close", Ico.X) { Native.closeClient(c.pkg) })
    } else {
        listOf(Action("Open", Ico.Play) { Native.openClient(c.pkg) })
    }
    if (!c.isOpen) return listOf(Action("Open", Ico.Play) { Native.openAccount(user) })
    val first = when {
        c.mode != ClientMode.Blocked -> Action(c.joinLabel, Ico.Rotate) { Native.rejoinAccount(user) }
        // "Banned" is one game's ban; Roblox itself has nothing to add.
        c.status != "Banned" -> Action("Recheck", Ico.Refresh) { Native.checkAccount(user) }
        else -> null
    }
    return listOfNotNull(first, Action("Close", Ico.X) { Native.stopAccount(user) })
}

/** The rest, behind the three dots. */
private fun moreActions(c: Client): List<Action> {
    val user = c.user ?: return emptyList()
    return listOfNotNull(
        if (!c.isOpen && c.mode != ClientMode.Blocked) Action("Join the game", Ico.Rotate) { Native.rejoinAccount(user) } else null,
        if (!c.isOpen && c.mode == ClientMode.Blocked && c.status != "Banned") Action("Recheck", Ico.Refresh) { Native.checkAccount(user) } else null,
        if (c.isOpen) Action("Kill", Ico.X, ask = true) { Native.killAccount(user) } else null,
        Action("Log out", Ico.LogOut, ask = true, danger = true) { Native.logoutAccount(user) },
        Action("Delete", Ico.Trash, ask = true, danger = true) { Native.deleteAccount(user) },
    )
}

@Composable
internal fun MoreMenu(model: AppModel, c: Client) {
    val more = moreActions(c)
    if (more.isEmpty()) return
    val free = model.pending[c.pkg] == null
    DotsMenu("More for ${c.name}", more.map { a ->
        MenuItem(a.label, a.icon, a.ask, a.danger, free) { model.act(c.pkg, c.name, a.label, a.call) }
    })
}

// ---- the page --------------------------------------------------------------

@Composable
internal fun ClientsPage(model: AppModel, open: (String) -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Head(model)
        Spacer(Modifier.height(10.dp))
        Problems(model)
        Load(model)
        Spacer(Modifier.height(10.dp))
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
                val fit = ((maxWidth + 10.dp) / (200.dp + 10.dp)).toInt().coerceAtLeast(1)
                val columns = minOf(fit, if (clients.size <= 2) 2 else if (clients.size <= 9) 3 else 4)
                val cards = clients.map<Client, @Composable (Modifier) -> Unit> { c ->
                    { m -> key(c.pkg) { ClientCard(model, c, m) { open(c.pkg) } } }
                }
                Grid(columns, cards, 10.dp)
            }
        }
        Spacer(Modifier.height(16.dp))
    }
}

@Composable
private fun Head(model: AppModel) {
    val st = model.stat
    val running = model.running
    val total = model.accounts.size
    val inGame = model.accounts.count { toneOf(it.status, running) == Tone.Ok }
    val doing = model.pending[AppModel.ALL]
    PageHeader(
        if (total == 0) "No accounts yet" else "$inGame of $total in game",
        when {
            total == 0 -> "Sign in to Roblox inside a client and Monke adds the account by itself"
            !running -> "Monitoring is off"
            st.rejoins == 0 -> "Monitoring for ${fmtSession(st.uptimeSecs)}"
            else -> "Monitoring for ${fmtSession(st.uptimeSecs)}, ${st.rejoins} ${if (st.rejoins == 1) "rejoin" else "rejoins"}"
        },
    ) {
        PrimaryButton(
            text = when (model.transition) {
                true -> "Starting…"
                false -> "Stopping…"
                null -> if (running) "Stop monitoring" else "Start monitoring"
            },
            icon = if (running) Ico.Square else Ico.Play,
            danger = running,
            busy = model.transition != null,
        ) { model.toggleMonitoring() }
        GhostButton("Open all", Ico.Play, busy = doing == "Open all", enabled = doing == null && model.canOpenAny) {
            model.actAll("Open all") { Native.openAllClients(false) }
        }
        DotsMenu("More for all clients", listOf(
            MenuItem("Close all", Ico.X, ask = true, enabled = doing == null && model.clients.any { it.isOpen }) {
                model.actAll("Close all") { Native.closeAllClients() }
            },
            MenuItem("Scan phone", Ico.Scan, enabled = !model.scanning) { model.scan() },
            MenuItem("Log out all", Ico.LogOut, ask = true, danger = true, enabled = doing == null && total > 0) {
                model.actAll("Log out all") { Native.logoutAllAccounts() }
            },
        ), busy = doing != null && doing != "Open all" || model.scanning)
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

/** The phone in one line: a name, a number and a thin bar each. */
@Composable
private fun Load(model: AppModel) {
    val l = model.live
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
        listOf("RAM" to (l.ramPct10 + 5) / 10, "CPU" to l.cpuPct, "Disk" to l.diskPct).forEach { (name, pct) ->
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                Text(name, color = Fg3, fontSize = META)
                Spacer(Modifier.width(6.dp))
                Text("$pct%", color = Fg, fontSize = META, fontWeight = FontWeight.SemiBold, maxLines = 1, modifier = Modifier.width(34.dp))
                Spacer(Modifier.width(4.dp))
                Box(Modifier.weight(1f).height(4.dp).background(Surface4, RoundedCornerShape(2.dp))) {
                    Box(Modifier.fillMaxWidth((pct / 100f).coerceIn(0f, 1f)).fillMaxHeight().background(loadColor(pct), RoundedCornerShape(2.dp)))
                }
            }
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
                    Text(f.user, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(f.pkg, color = Fg3, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis)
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

/** What the client shows right now, or why there is nothing to see. */
@Composable
internal fun Picture(model: AppModel, c: Client, modifier: Modifier, touch: Boolean = false) {
    val screen = Screens.all[c.pkg]
    val doing = model.pending[c.pkg]
    Box(modifier.aspectRatio(16f / 9f).background(Ground), contentAlignment = Alignment.Center) {
        if (c.open && !c.outside && screen != null) {
            LiveView(c.pkg, screen, touch, Modifier.fillMaxSize())
        } else {
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.padding(horizontal = 12.dp)) {
                Icon(if (c.isOpen) Ico.Phone else Ico.Power, Idle, 22.dp)
                Spacer(Modifier.height(6.dp))
                Text(
                    when {
                        c.outside -> "On the phone’s own screen"
                        c.isOpen -> "Opening…"
                        else -> "Closed"
                    },
                    color = Fg3, fontSize = META, textAlign = TextAlign.Center,
                )
            }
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

@Composable
private fun ClientCard(model: AppModel, c: Client, modifier: Modifier, open: () -> Unit) {
    val look = model.lookOf(c)
    val free = model.pending[c.pkg] == null
    val shape = RoundedCornerShape(RADIUS)
    Column(modifier.clip(shape).background(Surface2).border(1.dp, look.edge ?: Line, shape)) {
        Box(
            Modifier.clickable(enabled = c.open && !c.outside, role = Role.Button, onClick = open)
                .semantics { contentDescription = "Open client ${c.letter} large" },
        ) {
            Picture(model, c, Modifier.fillMaxWidth())
            val fps = Screens.fps[c.pkg]
            if (c.open && !c.outside && fps != null) {
                Text(
                    "$fps fps", color = Fg, fontSize = MICRO,
                    modifier = Modifier.align(Alignment.BottomEnd).padding(6.dp)
                        .background(Surface1, RoundedCornerShape(RADIUS_PILL)).padding(horizontal = 6.dp, vertical = 1.dp),
                )
            }
        }
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(c.letter, color = Fg3, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
            Spacer(Modifier.width(8.dp))
            Text(
                c.name, color = if (c.user == null) Fg2 else Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold,
                maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).heightIn(min = 18.dp),
            )
            if (c.user != null) MoreMenu(model, c) else Spacer(Modifier.height(30.dp))
        }
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(end = 6.dp)) {
                StateLabel(look.word, look.tone.color, if (look.tone == Tone.Bad) Err else Fg)
                Text(
                    look.more, color = look.moreColor, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(start = 15.dp),
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                mainActions(c).forEach { a ->
                    IconAction(a.icon, "${a.label}, ${c.name}", enabled = free) { model.act(c.pkg, c.name, a.label, a.call) }
                }
            }
        }
    }
}
