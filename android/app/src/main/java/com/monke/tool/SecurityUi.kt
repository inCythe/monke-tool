package com.monke.tool

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** All there is to see until the master password was typed. The clients go on behind it. */
@Composable
internal fun LockPage() {
    val model = AppModel.get(androidx.compose.ui.platform.LocalContext.current)
    var typed by remember { mutableStateOf("") }
    var error by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val (armed, confirm) = rememberConfirm()
    fun run(call: () -> String) {
        if (busy) return
        busy = true
        // Not this page's own scope: it goes away with the right password.
        model.scope.launch {
            val out = withContext(Dispatchers.Default) { call() }
            error = out
            typed = ""
            busy = false
        }
    }
    val unlock = { if (typed.isNotEmpty()) { val password = typed; run { Vault.unlock(password) } } }
    Box(Modifier.fillMaxSize().background(Night).imePadding(), contentAlignment = Alignment.Center) {
        Column(Modifier.widthIn(max = 340.dp).verticalScroll(rememberScrollState()).padding(16.dp).panel().padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Logo(64.dp)
            Spacer(Modifier.height(8.dp))
            Text("Monke is locked", color = Fg, fontSize = TITLE, fontWeight = FontWeight.Bold)
            Text("Monitoring goes on while it is.", color = Fg2, fontSize = META, textAlign = TextAlign.Center)
            Spacer(Modifier.height(14.dp))
            InlineField(typed, "Master password", number = false, modifier = Modifier.fillMaxWidth(), secret = true, onDone = unlock) { typed = it; error = "" }
            if (error.isNotEmpty()) Text(error, Modifier.padding(top = 6.dp), color = Err, fontSize = META)
            Spacer(Modifier.height(10.dp))
            PrimaryButton(if (busy) "Checking…" else "Unlock", Ico.Lock, danger = false, busy = busy, modifier = Modifier.fillMaxWidth(), enabled = typed.isNotEmpty() || busy, onClick = unlock)
            Spacer(Modifier.height(14.dp))
            val sure = armed == "reset"
            GhostButton(if (sure) "Delete them and remove the password?" else "Forgot the password", color = if (sure) Err else Fg2, enabled = !busy, quiet = !sure) {
                if (confirm("reset")) run(Vault::reset)
            }
            Text(
                "Without it, Monke has to delete its saved logins and the webhook URL. Your clients stay signed in.",
                color = Fg3, fontSize = MICRO, lineHeight = 14.sp, textAlign = TextAlign.Center,
            )
        }
    }
}

/** The Security group of the settings. */
@Composable
internal fun SecuritySettings(model: AppModel) {
    var old by remember { mutableStateOf("") }
    var new by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf("") }
    val (armed, confirm) = rememberConfirm()
    fun run(what: String, done: String, call: () -> String) {
        if (busy.isNotEmpty()) return
        busy = what
        model.scope.launch {
            val err = withContext(Dispatchers.Default) { call() }
            busy = ""
            if (err.isEmpty()) {
                old = ""; new = ""; again = ""
                if (done.isNotEmpty()) model.toast(done)
            } else model.toast(err, error = true)
        }
    }
    val has = Vault.hasPassword
    val stack = narrow()
    val rows = ArrayList<@Composable () -> Unit>()
    rows += {
        SettingRow(
            if (Vault.ready) "Encryption is on" else "Encryption is off",
            if (Vault.ready) "Monke’s saved logins and the webhook URL. The logins inside the clients are Roblox’s own files and can’t be encrypted while a client uses them."
            else if (Vault.none) "This phone’s key store does not work (${Vault.problem.ifEmpty { "no reason given" }}). A master password turns encryption on without it."
            else "Monke’s key can’t be read (${Vault.problem.ifEmpty { "the phone has not answered yet" }}). Restart the phone and look again. A new key deletes the saved logins and the webhook URL.",
            stack = stack,
        ) {
            if (!Vault.ready && !has && !Vault.none) {
                val sure = armed == "new"
                GhostButton(if (sure) "Delete the old ones?" else "Start with a new key", Ico.Rotate, if (sure) Err else Fg, busy = busy == "new") {
                    if (confirm("new")) run("new", "", Vault::startAnew)
                }
            }
        }
    }
    rows += {
        SettingRow(if (has) "Change master password" else "Master password", if (has) "" else "Asked when Monke opens. At least 6 characters. Nobody can recover it for you.", stack = true) {
            Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
                val wide = Modifier.widthIn(max = 320.dp).fillMaxWidth()
                if (has) InlineField(old, "Current password", number = false, modifier = wide, secret = true) { old = it }
                InlineField(new, "New password", number = false, modifier = wide, secret = true) { new = it }
                InlineField(again, "New password again", number = false, modifier = wide, secret = true) { again = it }
                GhostButton(if (busy == "set") "Saving…" else if (has) "Change password" else "Set password", Ico.Lock, busy = busy == "set", enabled = new.isNotEmpty() && again.isNotEmpty() && (!has || old.isNotEmpty())) {
                    val (o, n) = old to new
                    if (new != again) model.toast("The two new passwords are not the same", error = true)
                    else run("set", if (has) "Password changed" else "Password set") { Vault.setPassword(o, n) }
                }
            }
        }
    }
    if (has) {
        rows += { SettingRow("Lock now", "Monitoring goes on", stack = false) { GhostButton("Lock", Ico.Lock) { Vault.lock() } } }
        rows += { SwitchRow("Lock when I leave Monke", "Else it asks only when Monke was closed", Vault.whenLeft) { v -> run("left", "") { Vault.askWhenLeft(v) } } }
        rows += {
            SwitchRow(
                "Strongest protection", "Only the password opens the saved data. After a restart of the phone or of Monke, nothing goes to Discord until you type it.",
                Vault.strict,
            ) { v -> run("strict", "") { Vault.askAlways(v) } }
        }
        rows += {
            SettingRow("Remove the password", "Type the current one above first. The data stays encrypted for this phone.", stack = stack) {
                GhostButton("Remove", Ico.Trash, Err, busy = busy == "remove", enabled = old.isNotEmpty()) {
                    val o = old
                    run("remove", "Password removed") { Vault.removePassword(o) }
                }
            }
        }
    }
    Rows(*rows.toTypedArray())
}
