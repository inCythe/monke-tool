package com.monke.tool

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Two-tap confirmation: the first tap arms the button for 3 s. */
@Composable
internal fun rememberConfirm(): Pair<String?, (String) -> Boolean> {
    var armed by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(armed) {
        if (armed != null) {
            delay(3_000)
            armed = null
        }
    }
    return armed to { key: String ->
        if (armed == key) {
            armed = null
            true
        } else {
            armed = key
            false
        }
    }
}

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

/**
 * One account. A coloured edge marks the ones that need a look. Name, buttons
 * and state share one line, also next to the open sidebar on a 960 dp wide
 * screen; a portrait phone gets the buttons under the name. `manage` adds the actions that end a session for good.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AccountRow(model: AppModel, a: Acc, manage: Boolean) {
    val busyAction = model.pending[a.pkg]
    val timing = model.timingOf(a)
    val secs = timing.secs
    val execTimer = timing.forExec
    val execMissing = timing.execMissing
    val tone = toneOf(a.status, model.running)
    val statusText = if (secs != null && !execTimer) "${a.status}, ${secs}s left" else a.status
    val execText = when {
        !model.execCheck || a.exec.isEmpty() -> null
        !execMissing -> "Executor loaded"
        secs != null && execTimer -> "Executor not loaded, ${secs}s"
        else -> "Executor not loaded"
    }
    val edge = when {
        tone == Tone.Bad -> Err
        execMissing -> Warn
        else -> Color.Transparent
    }
    val (armed, confirm) = rememberConfirm()

    @Composable
    fun chip(label: String, icon: Ico, color: Color = Fg, ask: Boolean = false, call: () -> String) {
        val isArmed = armed == label
        ActionChip(
            text = if (isArmed) "Sure?" else label,
            icon = icon,
            color = if (isArmed) Err else color,
            busy = busyAction == label,
            enabled = busyAction == null,
        ) {
            if (!ask || confirm(label)) model.act(a.pkg, a.user, label, call)
        }
    }
    val actions: @Composable () -> Unit = {
        val c = Client(a.pkg, a.user, a.status, a.open)
        if (c.open) chip("Front", Ico.Front) { Native.frontClient(a.pkg) }
        if (c.isOpen) chip("Close", Ico.Square) { Native.stopAccount(a.user) }
        else chip("Open", Ico.Play) { Native.openAccount(a.user) }
        if (c.mode == ClientMode.Blocked) {
            // "Banned" is one game's ban; Roblox itself has nothing to add.
            if (a.status != "Banned") chip("Recheck", Ico.Refresh) { Native.checkAccount(a.user) }
        } else if (c.isOpen) {
            chip(c.joinLabel, Ico.Rotate) { Native.rejoinAccount(a.user) }
        }
        if (manage) {
            if (c.isOpen) chip("Kill", Ico.X, ask = true) { Native.killAccount(a.user) }
            chip("Log out", Ico.LogOut, color = Err, ask = true) { Native.logoutAccount(a.user) }
            chip("Delete", Ico.Trash, color = Err, ask = true) { Native.deleteAccount(a.user) }
        }
    }
    val state: @Composable (Modifier) -> Unit = { m ->
        Column(m) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                StateLabel(statusText, tone.color, if (tone == Tone.Bad) Err else Fg)
                if (a.uptime.isNotBlank()) {
                    Text(shortTime(a.uptime), color = Fg3, fontSize = META, maxLines = 1, softWrap = false, modifier = Modifier.padding(start = 10.dp))
                }
            }
            if (execText != null) {
                Text(
                    execText, color = if (execMissing) Warn else Fg3, fontSize = MICRO, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(start = 15.dp),
                )
            }
        }
    }

    BoxWithConstraints(
        Modifier.fillMaxWidth().drawBehind { drawRect(edge, size = Size(4.dp.toPx(), size.height)) },
    ) {
        if (maxWidth >= (if (manage) 690.dp else 500.dp)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 7.dp, bottom = 7.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Identity(a, Modifier.weight(1f))
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) { actions() }
                Spacer(Modifier.width(12.dp))
                // As wide as its text, so the row ends at the right edge.
                state(Modifier)
            }
        } else {
            Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 12.dp, top = 10.dp, bottom = 10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Identity(a, Modifier.weight(1f))
                    state(Modifier)
                }
                Spacer(Modifier.height(8.dp))
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) { actions() }
            }
        }
    }
}

@Composable
private fun Identity(a: Acc, modifier: Modifier) {
    Column(modifier.padding(end = 10.dp)) {
        Text(a.user, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(a.pkg, color = Fg3, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
internal fun AccountList(model: AppModel, accs: List<Acc>, manage: Boolean) {
    ListCard {
        accs.forEachIndexed { i, a ->
            AccountRow(model, a, manage)
            if (i < accs.lastIndex) Divider()
        }
    }
}

/** Opens Roblox in every closed client, one after another, without joining. */
@Composable
internal fun OpenAllButton(model: AppModel) {
    if (model.clients.isEmpty()) return
    val doing = model.pending[AppModel.ALL]
    GhostButton("Open all", Ico.Play, busy = doing == "Open all", enabled = doing == null && model.canOpenAny) {
        model.actAll("Open all") { Native.openAllClients(false) }
    }
}

/** Closes every client; with monitoring on they stay closed until asked for. */
@Composable
internal fun CloseAllButton(model: AppModel) {
    if (model.clients.isEmpty()) return
    val (armed, confirm) = rememberConfirm()
    val doing = model.pending[AppModel.ALL]
    GhostButton(
        if (armed == "close") "Sure?" else "Close all", Ico.X, color = if (armed == "close") Err else Fg,
        busy = doing == "Close all", enabled = doing == null && model.clients.any { it.isOpen },
    ) { if (confirm("close")) model.actAll("Close all") { Native.closeAllClients() } }
}

/** A closed client that "Open all" would open; it leaves locked accounts out. */
internal val AppModel.canOpenAny: Boolean get() = clients.any { !it.isOpen && it.mode != ClientMode.Blocked }

/** Clients nobody is signed in to: they can still be opened and closed. */
@Composable
internal fun OtherClients(model: AppModel) {
    if (model.others.isEmpty()) return
    Spacer(Modifier.height(16.dp))
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).padding(end = 10.dp)) {
            Section("Not signed in", "Sign in inside the client and Monke adds the account by itself")
        }
        val doing = model.pending[AppModel.ALL]
        GhostButton("Open all", Ico.Play, busy = doing == "Open all", enabled = doing == null && model.others.any { !it.isOpen }) {
            model.actAll("Open all") { Native.openAllClients(true) }
        }
    }
    Spacer(Modifier.height(10.dp))
    ListCard {
        model.others.forEachIndexed { i, c ->
            Row(
                Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 7.dp, bottom = 7.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f).padding(end = 10.dp)) {
                    Text("Client ${c.letter}", color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1)
                    Text(c.pkg, color = Fg3, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    ClientActions(model, c) { label, icon, armed, busy, enabled, danger, onClick ->
                        ActionChip(label, icon, color = if (armed || danger) Err else Fg, busy = busy, enabled = enabled, onClick = onClick)
                    }
                }
                Spacer(Modifier.width(12.dp))
                StateLabel(c.status, toneOf(c, model.running).color)
            }
            if (i < model.others.lastIndex) Divider()
        }
    }
}

@Composable
internal fun AccountsPage(model: AppModel) {
    val scope = rememberCoroutineScope()
    var found by remember { mutableStateOf<List<Acc>>(emptyList()) }
    var scanning by remember { mutableStateOf(false) }
    var scanned by remember { mutableStateOf(false) }
    val loggingOutAll = model.pending[AppModel.ALL] == "Log out all"
    val (armed, confirm) = rememberConfirm()
    val accs = model.accounts
    val configured = accs.map { it.pkg }.toSet()
    val newFound = found.filter { it.pkg !in configured }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        PageHeader("Accounts", if (accs.isEmpty()) "None set up yet" else "${accs.size} set up on this phone") {
            OpenAllButton(model)
            CloseAllButton(model)
            GhostButton(if (scanning) "Scanning…" else "Scan phone", Ico.Scan, busy = scanning) {
                scanning = true
                scope.launch(Dispatchers.IO) {
                    val list = readFound()
                    withContext(Dispatchers.Main) {
                        found = list
                        scanning = false
                        scanned = true
                        model.refreshAccounts()
                        if (list.isEmpty()) model.toast("No signed-in Roblox client found. Sign in to one, then scan again.", error = true)
                    }
                }
            }
            GhostButton(
                when {
                    loggingOutAll -> "Logging out…"
                    armed == "all" -> "Tap again to log out all"
                    else -> "Log out all"
                },
                Ico.LogOut,
                color = Err,
                busy = loggingOutAll,
                enabled = accs.isNotEmpty() && !model.pending.containsKey(AppModel.ALL),
            ) {
                if (confirm("all")) {
                    found = emptyList()
                    model.actAll("Log out all") { Native.logoutAllAccounts() }
                }
            }
        }
        Spacer(Modifier.height(12.dp))

        if (newFound.isNotEmpty()) {
            Section("Found on this phone", "Not set up yet")
            Spacer(Modifier.height(10.dp))
            ListCard {
                newFound.forEachIndexed { i, f ->
                    Row(
                        Modifier.fillMaxWidth().padding(start = 14.dp, end = 10.dp, top = 10.dp, bottom = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Identity(f, Modifier.weight(1f))
                        GhostButton("Add", Ico.Plus, busy = model.pending[f.pkg] == "Add") {
                            model.act(f.pkg, f.user, "Add") { Native.addAccount(f.user, f.userId, f.pkg) }
                        }
                    }
                    if (i < newFound.lastIndex) Divider()
                }
            }
            Spacer(Modifier.height(18.dp))
        } else if (scanned && found.isNotEmpty()) {
            Text("Every signed-in client on this phone is already set up.", color = Fg3, fontSize = META)
            Spacer(Modifier.height(14.dp))
        }

        if (accs.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("Sign in to Roblox in each client. Monke adds signed-in clients by itself within a few seconds, or you can scan the phone now.", color = Fg2, fontSize = BODY)
            }
        } else {
            AccountList(model, accs, manage = true)
            Spacer(Modifier.height(10.dp))
            Text(
                "Open starts Roblox without joining, Join takes it into the game. Close leaves a client closed. Kill closes it, and monitoring starts it again. Log out removes the saved login and opens the client on the sign-up page.",
                color = Fg3, fontSize = META,
            )
        }
        OtherClients(model)
        Spacer(Modifier.height(24.dp))
    }
}
