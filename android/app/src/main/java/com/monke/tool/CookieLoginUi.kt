package com.monke.tool

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.compose.ui.unit.dp

@Composable internal fun cookieClientDialog(model: AppModel) { model.cookieClient?.let { CookieLoginDialog(model, it) } }

@Composable
internal fun CookieLoginDialog(model: AppModel, client: Client) {
    // Deliberately not rememberSaveable: a session must not enter saved UI state.
    var value by remember(client.pkg) { mutableStateOf("") }
    val busy = model.pending[client.pkg] == "Cookie login"
    AlertDialog(
        onDismissRequest = { if (!busy) { value = ""; model.cookieClient = null } },
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text("Cookie login") },
        text = { Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("${client.name}\n${client.pkg}")
            Text("Replaces this client's login and closes/reopens it. Compatible clones receive login support if needed. The login request goes to Roblox and this client; existing account-export settings still apply.")
            OutlinedTextField(value, { value = it }, label = { Text(".ROBLOSECURITY value") },
                visualTransformation = PasswordVisualTransformation(), enabled = !busy, singleLine = true)
        } },
        confirmButton = { TextButton(enabled = !busy && value.isNotBlank(), onClick = {
            val supplied = value; value = ""
            model.cookieSignIn(client, supplied)
        }) { Text(if (busy) "Signing in…" else "Sign in") } },
        dismissButton = { TextButton(enabled = !busy, onClick = { value = ""; model.cookieClient = null }) { Text("Cancel") } },
    )
}
