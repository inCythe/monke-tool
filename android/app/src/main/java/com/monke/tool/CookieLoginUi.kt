package com.monke.tool

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy

@Composable internal fun cookieClientDialog(model: AppModel) {
    model.cookieClient?.let { CookieLoginDialog(model, it) }
}

@Composable
internal fun CookieLoginDialog(model: AppModel, client: Client) {
    // Never save credentials in activity or navigation state.
    var value by remember(client.pkg) { mutableStateOf("") }
    val busy = model.pending[client.pkg] == "Cookie login"
    val close = { if (!busy) { value = ""; model.cookieError = ""; model.cookieClient = null } }
    val submit = {
        if (!busy && value.isNotBlank()) {
            val supplied = value; value = ""; model.cookieError = ""
            model.cookieSignIn(client, supplied)
        }
    }
    Dialog(
        onDismissRequest = close,
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn, usePlatformDefaultWidth = false),
    ) {
        Column(
            Modifier.padding(16.dp).widthIn(max = 440.dp).fillMaxWidth().imePadding()
                .verticalScroll(rememberScrollState()).panel().padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Badge(client.letter, Tone.Idle, 38.dp)
                Column(Modifier.weight(1f)) {
                    Text("Cookie login", color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.Bold)
                    Text(appName(client.pkg), color = Fg2, fontSize = META)
                }
            }
            Text("Save your session to this client. Roblox checks the login when it opens.", color = Fg2, fontSize = BODY, lineHeight = 20.sp)
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(".ROBLOSECURITY", color = Fg3, fontSize = MICRO, fontWeight = FontWeight.SemiBold)
                InlineField(value, "Paste cookie value", number = false, secret = true,
                    enabled = !busy, modifier = Modifier.fillMaxWidth(), onDone = submit) {
                    value = it; model.cookieError = ""
                }
            }
            if (model.cookieError.isNotEmpty()) Text(model.cookieError, color = Err, fontSize = META, lineHeight = 18.sp)
            Text("Replaces this client's saved session and restarts it. Existing account-export settings still apply.", color = Fg3, fontSize = MICRO, lineHeight = 16.sp)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GhostButton("Cancel", enabled = !busy, modifier = Modifier.weight(1f), onClick = close)
                PrimaryButton(if (busy) "Saving…" else "Save & open", Ico.User, danger = false,
                    busy = busy, enabled = value.isNotBlank() || busy, modifier = Modifier.weight(1f), onClick = submit)
            }
        }
    }
}
