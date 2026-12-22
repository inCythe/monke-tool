package com.monke.tool

import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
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
 * One account. Wide rows put everything on one line; narrow rows stack the
 * identity, the pills and a wrapping action bar so nothing is clipped on a
 * portrait phone.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AccountRow(model: AppModel, a: Acc, manage: Boolean) {
    val busyAction = model.pending[a.user]
    val busy = busyAction != null
    val base = model.timerBases[a.user]
    val parsed = parseTimer(a.timer)
    val kind = base?.kind ?: parsed?.first
    val secs = base?.let { (it.secs - ((model.now - it.at) / 1000L).toInt()).coerceAtLeast(0) } ?: parsed?.second
    val execTimer = kind == "exec"
    val statusText = if (secs != null && !execTimer) "${a.status} · ${secs}s" else a.status
    val exec: Pair<String, Color>? = if (model.execCheck && a.exec.isNotEmpty()) {
        if (a.exec == "loaded") {
            "Executor loaded" to Ok
        } else {
            (if (secs != null && execTimer) "Executor not loaded · ${secs}s" else "Executor not loaded") to Warn
        }
    } else {
        null
    }
    val (armed, confirm) = rememberConfirm()

    val actions: @Composable (Boolean) -> Unit = { labels ->
        @Composable
        fun chip(label: String, icon: Ico, color: Color = Fg2, key: String = label, call: () -> String) {
            ActionChip(
                text = if (armed == key) "Confirm?" else label,
                icon = icon,
                color = if (armed == key) Err else color,
                busy = busyAction == label,
                enabled = !busy,
                showLabel = labels || armed == key,
            ) {
                model.act(a.user, label, call)
            }
        }
        chip("Start", Ico.Play) { Native.launchAccount(a.user) }
        chip("Stop", Ico.Square) { Native.stopAccount(a.user) }
        chip("Rejoin", Ico.Rotate) { Native.rejoinAccount(a.user) }
        chip("Kill", Ico.X) { Native.killAccount(a.user) }
        if (manage) {
            ActionChip(
                text = if (armed == "logout") "Confirm?" else "Logout",
                icon = Ico.LogOut,
                color = if (armed == "logout") Err else Warn,
                busy = busyAction == "Logout",
                enabled = !busy,
                showLabel = labels || armed == "logout",
            ) {
                if (confirm("logout")) model.act(a.user, "Logout") { Native.logoutAccount(a.user) }
            }
            ActionChip(
                text = if (armed == "delete") "Confirm?" else "Delete",
                icon = Ico.Trash,
                color = Err,
                busy = busyAction == "Delete",
                enabled = !busy,
                showLabel = labels || armed == "delete",
            ) {
                if (confirm("delete")) model.act(a.user, "Delete") { Native.deleteAccount(a.user) }
            }
        }
    }

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val wide = maxWidth >= 640.dp
        val labels = maxWidth >= (if (manage) 980.dp else 860.dp)
        if (wide) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Avatar(a.user)
                Spacer(Modifier.width(11.dp))
                Identity(a, Modifier.weight(1f))
                if (a.uptime.isNotBlank()) {
                    Text(a.uptime, color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false)
                    Spacer(Modifier.width(10.dp))
                }
                Pill(statusText, statusColor(a.status), dot = true)
                if (exec != null) {
                    Spacer(Modifier.width(6.dp))
                    Pill(exec.first, exec.second)
                }
                Spacer(Modifier.width(12.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    actions(labels)
                }
            }
        } else {
            Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Avatar(a.user)
                    Spacer(Modifier.width(11.dp))
                    Identity(a, Modifier.weight(1f))
                    Pill(statusText, statusColor(a.status), dot = true)
                }
                if (exec != null || a.uptime.isNotBlank()) {
                    Spacer(Modifier.height(8.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (exec != null) Pill(exec.first, exec.second)
                        Spacer(Modifier.weight(1f))
                        if (a.uptime.isNotBlank()) Text("up ${a.uptime}", color = Fg3, fontSize = MICRO)
                    }
                }
                Spacer(Modifier.height(10.dp))
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) { actions(true) }
            }
        }
    }
}

@Composable
private fun Avatar(user: String) {
    Box(Modifier.size(32.dp).background(Surface4, CircleShape), contentAlignment = Alignment.Center) {
        Text(user.take(1).uppercase(), color = Fg, fontSize = BODY, fontWeight = FontWeight.Bold)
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
        PageHeader("Accounts", "${accs.size} configured") {
            GhostButton(if (scanning) "Scanning…" else "Scan phone", Ico.Scan, busy = scanning) {
                scanning = true
                scope.launch(Dispatchers.IO) {
                    val list = readFound()
                    withContext(Dispatchers.Main) {
                        found = list
                        scanning = false
                        scanned = true
                        model.refreshAccounts()
                        if (list.isEmpty()) model.toast("No signed-in Roblox client found", error = true)
                    }
                }
            }
            GhostButton(
                when {
                    loggingOutAll -> "Logging out…"
                    armed == "all" -> "Tap again to confirm"
                    else -> "Logout all"
                },
                Ico.LogOut,
                color = if (armed == "all") Err else Warn,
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
                            if (err.isNotBlank()) model.toast("Logout all failed: $err", error = true)
                            else model.toast("All clients logged out")
                        }
                    }
                }
            }
        }
        Spacer(Modifier.height(16.dp))

        if (newFound.isNotEmpty()) {
            Section("Found on this phone", "${newFound.size} not configured")
            Spacer(Modifier.height(10.dp))
            ListCard {
                newFound.forEachIndexed { i, f ->
                    Row(
                        Modifier.fillMaxWidth().padding(start = 14.dp, end = 10.dp, top = 10.dp, bottom = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Avatar(f.user)
                        Spacer(Modifier.width(11.dp))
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
            Text("Every client on this phone is already configured.", color = Fg3, fontSize = META)
            Spacer(Modifier.height(14.dp))
        }

        Section("Configured", "${accs.size} account(s)")
        Spacer(Modifier.height(10.dp))
        if (accs.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("Nothing configured yet", color = Fg, fontSize = BODY)
                Spacer(Modifier.height(3.dp))
                Text("Sign in to Roblox in each client, then scan this phone and add the accounts it finds. Signed-in clients are also added automatically within a few seconds.", color = Fg3, fontSize = META)
            }
        } else {
            AccountList(model, accs, manage = true)
        }
        Spacer(Modifier.height(24.dp))
    }
}
