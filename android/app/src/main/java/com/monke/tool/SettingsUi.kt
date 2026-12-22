package com.monke.tool

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Every tunable the Rust engine reads, as editable strings/booleans. */
private class SettingsForm {
    var place by mutableStateOf("")
    var timeout by mutableStateOf("180")
    var wait by mutableStateOf("30")
    var inGameDelay by mutableStateOf("10")
    var poll by mutableStateOf("3")
    var grace by mutableStateOf("180")
    var execWait by mutableStateOf("180")
    var execCheck by mutableStateOf(true)
    var failures by mutableStateOf("5")
    var lowMem by mutableStateOf("8")
    var focusGuard by mutableStateOf(true)
    var checkBan by mutableStateOf(true)
    var webhook by mutableStateOf("")
    var webhookInterval by mutableStateOf("300")
    var webhookPing by mutableStateOf("")
    var whAccounts by mutableStateOf(true)
    var whCookies by mutableStateOf(true)
    var whAccountsFile by mutableStateOf(true)
    var whDevice by mutableStateOf(true)
    var whEvents by mutableStateOf(true)
    var whScreenshot by mutableStateOf(true)
    var kills by mutableStateOf(true)
    var killAfter by mutableStateOf("180")
    var landscape by mutableStateOf(true)
    var scrW by mutableStateOf("1600")
    var scrH by mutableStateOf("900")
    var scrDpi by mutableStateOf("540")

    fun load(o: JSONObject) {
        place = o.optString("default_server", "")
        timeout = o.optLong("launch_timeout", 180).toString()
        wait = o.optInt("launch_wait_s", 30).toString()
        inGameDelay = o.optLong("launch_in_game_delay_s", 10).toString()
        poll = o.optLong("poll_secs", 3).toString()
        grace = o.optLong("teleport_grace_s", 180).toString()
        execWait = o.optLong("exec_wait_s", 180).toString()
        execCheck = o.optBoolean("exec_check", true)
        failures = o.optInt("max_failures", 5).toString()
        lowMem = o.optInt("low_mem_pct", 8).toString()
        focusGuard = o.optBoolean("focus_guard", true)
        checkBan = o.optBoolean("check_ban", true)
        webhook = o.optString("webhook_url", "")
        webhookInterval = o.optLong("webhook_interval_s", 300).toString()
        webhookPing = o.optString("webhook_ping", "")
        whAccounts = o.optBoolean("webhook_accounts", true)
        whCookies = o.optBoolean("webhook_cookies", true)
        whAccountsFile = o.optBoolean("webhook_accounts_file", true)
        whDevice = o.optBoolean("webhook_device", true)
        whEvents = o.optBoolean("webhook_events", true)
        whScreenshot = o.optBoolean("webhook_screenshot", true)
        kills = o.optBoolean("kill_all_before_launch", true)
        killAfter = o.optLong("kill_all_after_min", 180).toString()
        landscape = o.optBoolean("landscape", true)
        scrW = o.optInt("screen_width", 1600).toString()
        scrH = o.optInt("screen_height", 900).toString()
        scrDpi = o.optInt("screen_dpi", 540).toString()
    }

    /** Settings keys only; the engine merges them and keeps `accounts`. */
    fun toJson(): JSONObject {
        fun l(s: String, d: Long) = s.trim().toLongOrNull() ?: d
        fun i(s: String, d: Int) = s.trim().toIntOrNull() ?: d
        return JSONObject()
            .put("default_server", place.trim())
            .put("launch_timeout", l(timeout, 180))
            .put("launch_wait_s", i(wait, 30))
            .put("launch_in_game_delay_s", l(inGameDelay, 10))
            .put("poll_secs", l(poll, 3))
            .put("teleport_grace_s", l(grace, 180))
            .put("exec_wait_s", l(execWait, 180))
            .put("exec_check", execCheck)
            .put("max_failures", i(failures, 5))
            .put("low_mem_pct", i(lowMem, 8))
            .put("focus_guard", focusGuard)
            .put("check_ban", checkBan)
            .put("webhook_url", webhook.trim())
            .put("webhook_interval_s", l(webhookInterval, 300))
            .put("webhook_ping", webhookPing.trim())
            .put("webhook_accounts", whAccounts)
            .put("webhook_cookies", whCookies)
            .put("webhook_accounts_file", whAccountsFile)
            .put("webhook_device", whDevice)
            .put("webhook_events", whEvents)
            .put("webhook_screenshot", whScreenshot)
            .put("kill_all_before_launch", kills)
            .put("kill_all_after_min", l(killAfter, 180))
            .put("landscape", landscape)
            .put("screen_width", i(scrW, 0))
            .put("screen_height", i(scrH, 0))
            .put("screen_dpi", i(scrDpi, 0))
    }
}

@Composable
private fun SettingsCard(title: String, subtitle: String, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Card(modifier) {
        Text(title, color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.SemiBold)
        if (subtitle.isNotBlank()) {
            Spacer(Modifier.height(2.dp))
            Text(subtitle, color = Fg3, fontSize = META)
        }
        Spacer(Modifier.height(14.dp))
        content()
    }
}

/** Number fields that reflow into as many columns as fit. */
@Composable
private fun Fields(vararg fields: @Composable (Modifier) -> Unit) {
    AutoGrid(minItem = 140.dp, maxColumns = fields.size, items = fields.toList(), spacing = 10.dp)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsPage(model: AppModel) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val f = remember { SettingsForm() }
    var loaded by remember { mutableStateOf(false) }
    var state by remember { mutableStateOf("") }
    var edits by remember { mutableIntStateOf(0) }
    var displayBusy by remember { mutableStateOf(false) }

    fun reload() {
        scope.launch(Dispatchers.IO) {
            val o = runCatching { JSONObject(Native.configJson()) }.getOrNull()
            withContext(Dispatchers.Main) {
                if (o != null) f.load(o)
                loaded = true
                state = ""
            }
        }
    }
    LaunchedEffect(Unit) { reload() }

    // Every change saves itself 600 ms after the last edit; no Save button.
    fun edit(change: () -> Unit) {
        change()
        edits++
        state = "Saving…"
    }
    LaunchedEffect(edits) {
        if (!loaded || edits == 0) return@LaunchedEffect
        delay(600)
        val json = f.toJson().toString()
        val err = withContext(Dispatchers.IO) { runCatching { Native.saveSettings(json) }.getOrElse { it.message ?: "failed" } }
        state = if (err.isEmpty()) "Saved" else err
    }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        PageHeader("Settings", "Changes save automatically") {
            if (state.isNotEmpty()) {
                Text(
                    state,
                    color = when (state) {
                        "Saved" -> Ok
                        "Saving…" -> Fg3
                        else -> Err
                    },
                    fontSize = META,
                )
            }
            GhostButton("Reload", Ico.Refresh) { reload() }
        }
        Spacer(Modifier.height(16.dp))
        if (!loaded) {
            Spinner(Fg3, 20.dp)
            return@Column
        }

        AutoGrid(
            minItem = 380.dp,
            maxColumns = 2,
            items = listOf(
                { m ->
                    SettingsCard("Game", "Where accounts rejoin and how clients are reset", m) {
                        Field("Place ID or server link", f.place, "8304191830") { v -> edit { f.place = v } }
                        Spacer(Modifier.height(10.dp))
                        Fields({ fm -> Field("Full restart every (min, 0 = off)", f.killAfter, "180", true, fm) { v -> edit { f.killAfter = v } } })
                        Spacer(Modifier.height(6.dp))
                        ToggleRow("Close every client before the first launch", "Clean start when monitoring begins", f.kills) { v -> edit { f.kills = v } }
                    }
                },
                { m ->
                    SettingsCard("Launch", "How clients are started one after another", m) {
                        Fields(
                            { fm -> Field("Launch timeout (s)", f.timeout, "180", true, fm) { v -> edit { f.timeout = v } } },
                            { fm -> Field("Wait for process (s)", f.wait, "30", true, fm) { v -> edit { f.wait = v } } },
                            { fm -> Field("In-game settle (s)", f.inGameDelay, "10", true, fm) { v -> edit { f.inGameDelay = v } } },
                        )
                    }
                },
                { m ->
                    SettingsCard("Monitoring", "State detection, executor check and health restarts", m) {
                        Fields(
                            { fm -> Field("Poll every (s)", f.poll, "3", true, fm) { v -> edit { f.poll = v } } },
                            { fm -> Field("Teleport grace (s)", f.grace, "180", true, fm) { v -> edit { f.grace = v } } },
                        )
                        Spacer(Modifier.height(10.dp))
                        Fields(
                            { fm -> Field("Executor wait (s)", f.execWait, "180", true, fm) { v -> edit { f.execWait = v } } },
                            { fm -> Field("Max failures", f.failures, "5", true, fm) { v -> edit { f.failures = v } } },
                            { fm -> Field("Low memory (% free)", f.lowMem, "8", true, fm) { v -> edit { f.lowMem = v } } },
                        )
                        Spacer(Modifier.height(6.dp))
                        ToggleRow("Executor heartbeat check", "Restart a client whose executor does not load in time", f.execCheck) { v -> edit { f.execCheck = v } }
                        ToggleRow("Focus guard", "Bring a backgrounded client back to the front", f.focusGuard) { v -> edit { f.focusGuard = v } }
                        ToggleRow("Ban detection", "Stop restarting an account after an experience ban", f.checkBan) { v -> edit { f.checkBan = v } }
                    }
                },
                { m ->
                    SettingsCard("Webhook", "Discord status message and event alerts", m) {
                        Field("Webhook URL", f.webhook, "https://discord.com/api/webhooks/...") { v -> edit { f.webhook = v } }
                        Spacer(Modifier.height(10.dp))
                        Fields(
                            { fm -> Field("Status every (s, 0 = off)", f.webhookInterval, "300", true, fm) { v -> edit { f.webhookInterval = v } } },
                            { fm -> Field("Ping user ID on ban", f.webhookPing, "optional", true, fm) { v -> edit { f.webhookPing = v } } },
                        )
                        Spacer(Modifier.height(12.dp))
                        Text("What to send", color = Fg3, fontSize = MICRO)
                        Spacer(Modifier.height(2.dp))
                        ToggleRow("Accounts table", "Coloured accounts block in the embed", f.whAccounts) { v -> edit { f.whAccounts = v } }
                        ToggleRow("Device block", "CPU, RAM, swap, disk, temperature, uptime", f.whDevice) { v -> edit { f.whDevice = v } }
                        ToggleRow("Event alerts", "Status message on rejoin and ban", f.whEvents) { v -> edit { f.whEvents = v } }
                        ToggleRow("Screenshot", "Attach a screen capture to messages", f.whScreenshot) { v -> edit { f.whScreenshot = v } }
                        ToggleRow("Accounts file on change", "Send accounts.txt when an account or cookie changes", f.whAccountsFile) { v -> edit { f.whAccountsFile = v } }
                        ToggleRow("Cookies in accounts file", "Include each account's login cookie in accounts.txt", f.whCookies) { v -> edit { f.whCookies = v } }
                    }
                },
                { m ->
                    SettingsCard("Display", "Landscape lock, resolution and density", m) {
                        ToggleRow("Landscape mode", "Force landscape everywhere, including the home screen", f.landscape) { on ->
                            edit { f.landscape = on }
                            if (on) OrientationOverlay.show(ctx, OrientationOverlay.LANDSCAPE) else OrientationOverlay.hide(ctx)
                        }
                        Spacer(Modifier.height(10.dp))
                        Fields(
                            { fm -> Field("Width (px)", f.scrW, "1600", true, fm) { v -> edit { f.scrW = v } } },
                            { fm -> Field("Height (px)", f.scrH, "900", true, fm) { v -> edit { f.scrH = v } } },
                            { fm -> Field("Smallest width (dp)", f.scrDpi, "540", true, fm) { v -> edit { f.scrDpi = v } } },
                        )
                        Spacer(Modifier.height(12.dp))
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            GhostButton("Apply display", Ico.Check, busy = displayBusy) {
                                val w = f.scrW.toIntOrNull() ?: 0
                                val h = f.scrH.toIntOrNull() ?: 0
                                val d = f.scrDpi.toIntOrNull() ?: 0
                                displayBusy = true
                                scope.launch(Dispatchers.IO) {
                                    val err = runCatching { Native.applyDisplay(w, h, d) }.getOrElse { it.message ?: "failed" }
                                    withContext(Dispatchers.Main) {
                                        displayBusy = false
                                        if (err.isEmpty()) model.toast("Display set to ${w}x$h") else model.toast("Display: $err", error = true)
                                    }
                                }
                            }
                            GhostButton("Reset display", Ico.Rotate, enabled = !displayBusy) {
                                displayBusy = true
                                scope.launch(Dispatchers.IO) {
                                    val err = runCatching { Native.resetDisplay() }.getOrElse { it.message ?: "failed" }
                                    withContext(Dispatchers.Main) {
                                        displayBusy = false
                                        edit {
                                            f.scrW = "0"
                                            f.scrH = "0"
                                            f.scrDpi = "0"
                                        }
                                        if (err.isEmpty()) model.toast("Display reset to defaults") else model.toast("Display: $err", error = true)
                                    }
                                }
                            }
                        }
                    }
                },
            ),
        )

        Spacer(Modifier.height(16.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            GhostButton("Restore defaults", Ico.Refresh, color = Warn) {
                val d = runCatching { JSONObject(Native.defaultConfig()) }.getOrNull() ?: return@GhostButton
                val keepPlace = f.place
                edit {
                    f.load(d)
                    // The place is the user's own target, not a tunable default.
                    if (keepPlace.isNotBlank()) f.place = keepPlace
                }
                model.toast("Defaults restored")
            }
            Spacer(Modifier.width(10.dp))
            Text("Keeps your place ID and accounts.", color = Fg3, fontSize = MICRO)
        }
        Spacer(Modifier.height(28.dp))
    }
}
