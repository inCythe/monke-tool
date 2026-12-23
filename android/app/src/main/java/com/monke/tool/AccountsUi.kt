package com.monke.tool

import androidx.compose.foundation.layout.Arrangement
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

/**
 * One account. A coloured edge marks the ones that need a look. Wide rows put
 * everything on one line; narrow rows stack so nothing is clipped on a
 * portrait phone. `manage` adds the actions that end a session for good.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AccountRow(model: AppModel, a: Acc, manage: Boolean) {
    val busyAction = model.pending[a.user]
    val base = model.timerBases[a.user]
    val parsed = parseTimer(a.timer)
    val kind = base?.kind ?: parsed?.first
    val secs = base?.let { (it.secs - ((model.now - it.at) / 1000L).toInt()).coerceAtLeast(0) } ?: parsed?.second
    val execTimer = kind == "exec"
    val tone = toneOf(a.status, model.running)
    val statusText = if (secs != null && !execTimer) "${a.status}, ${secs}s left" else a.status
    val execMissing = model.execCheck && a.exec.isNotEmpty() && a.exec != "loaded"
    val execText = when {
        !model.execCheck || a.exec.isEmpty() -> null
        !execMissing -> "Executor loaded"
        secs != null && execTimer -> "Executor not loaded, ${secs}s left"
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
            text = if (isArmed) "Tap again" else label,
            icon = icon,
            color = if (isArmed) Err else color,
            busy = busyAction == label,
            enabled = busyAction == null,
        ) {
            if (!ask || confirm(label)) model.act(a.user, label, call)
        }
    }
    val actions: @Composable () -> Unit = {
        if (a.status == "Offline" || a.status == "Idle") {
            chip("Start", Ico.Play) { Native.launchAccount(a.user) }
        } else {
            chip("Rejoin", Ico.Rotate) { Native.rejoinAccount(a.user) }
            chip("Stop", Ico.Square) { Native.stopAccount(a.user) }
        }
        if (manage) {
            chip("Kill", Ico.X, ask = true) { Native.killAccount(a.user) }
            chip("Log out", Ico.LogOut, color = Err, ask = true) { Native.logoutAccount(a.user) }
            chip("Delete", Ico.Trash, color = Err, ask = true) { Native.deleteAccount(a.user) }
        }
    }
    val state: @Composable (Modifier) -> Unit = { m ->
        Column(m) {
            StateLabel(statusText, tone.color, if (tone == Tone.Bad) Err else Fg)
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
        if (maxWidth >= (if (manage) 800.dp else 600.dp)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 16.dp, end = 10.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Identity(a, Modifier.weight(1f))
                state(Modifier.weight(1f))
                Text(a.uptime, color = Fg3, fontSize = META, maxLines = 1, softWrap = false)
                Spacer(Modifier.width(14.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) { actions() }
            }
        } else {
            Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 12.dp, top = 10.dp, bottom = 10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Identity(a, Modifier.weight(1f))
                    state(Modifier)
                    if (a.uptime.isNotBlank()) {
                        Text(a.uptime, color = Fg3, fontSize = META, maxLines = 1, softWrap = false, modifier = Modifier.padding(start = 14.dp))
                    }
                }
                Spacer(Modifier.height(10.dp))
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

@Composable
internal fun AccountsPage(model: AppModel) {
    val scope = rememberCoroutineScope()
    var found by remember { mutableStateOf<List<Acc>>(emptyList()) }
    var scanning by remember { mutableStateOf(false) }
    var scanned by remember { mutableStateOf(false) }
    var loggingOutAll by remember { mutableStateOf(false) }
    val (armed, confirm) = rememberConfirm()
    val accs = model.accounts
    val configured = accs.map { it.pkg }.toSet()
    val newFound = found.filter { it.pkg !in configured }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        PageHeader("Accounts", if (accs.isEmpty()) "None set up yet" else "${accs.size} set up on this phone") {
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
                enabled = accs.isNotEmpty(),
            ) {
                if (confirm("all")) {
                    loggingOutAll = true
                    scope.launch(Dispatchers.IO) {
                        val err = runCatching { Native.logoutAllAccounts() }.getOrElse { it.message ?: "failed" }
                        withContext(Dispatchers.Main) {
                            loggingOutAll = false
                            found = emptyList()
                            model.refreshAccounts()
                            if (err.isNotBlank()) model.toast("Log out all failed: $err", error = true)
                            else model.toast("All accounts logged out. The clients are on the sign-up page.")
                        }
                    }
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
                        GhostButton("Add", Ico.Plus, busy = model.pending[f.user] == "Add") {
                            model.act(f.user, "Add") { Native.addAccount(f.user, f.userId, f.pkg) }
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
                "Stop closes a client and leaves it closed. Kill closes it, and monitoring starts it again. Log out removes the saved login and opens the client on the sign-up page.",
                color = Fg3, fontSize = META,
            )
        }
        Spacer(Modifier.height(24.dp))
    }
}
