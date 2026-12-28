package com.monke.tool

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Every tunable the Rust engine reads, as editable strings/booleans. */
private class SettingsForm {
    /** Values as last loaded or saved; only differences are written back. */
    private var saved = JSONObject()

    fun markSaved(values: JSONObject = toJson()) {
        saved = values
    }

    /** Edited keys only, so a page left open cannot undo a change that came
     *  from the dashboard in the meantime. */
    fun changes(): JSONObject {
        val now = toJson()
        val out = JSONObject()
        now.keys().forEach { k -> if (now.get(k).toString() != saved.opt(k).toString()) out.put(k, now.get(k)) }
        return out
    }

    var place by mutableStateOf("")
    var timeout by mutableStateOf("180")
    var wait by mutableStateOf("30")
    var inGameDelay by mutableStateOf("10")
    var poll by mutableStateOf("3")
    var grace by mutableStateOf("180")
    var execWait by mutableStateOf("180")
    var execCheck by mutableStateOf(true)
    /** Saved but not shown: the engine does not use `max_failures` today. */
    var failures by mutableStateOf("5")
    var lowMem by mutableStateOf("0")
    var checkBan by mutableStateOf(false)
    var checkLocked by mutableStateOf(true)
    var clientHeight by mutableStateOf(720)
    var cardRefresh by mutableStateOf("1000")
    var liveFps by mutableStateOf("30")
    var clientFps by mutableStateOf("0")
    var cardPx by mutableStateOf("360")
    var showPics by mutableStateOf(true)
    var showBar by mutableStateOf(true)
    var dimClosed by mutableStateOf(true)
    var launchOrder by mutableStateOf("listed")
    var startDelay by mutableStateOf("0")
    var cooldown by mutableStateOf("15")
    var wakeLock by mutableStateOf(true)
    var whRejoin by mutableStateOf(true)
    var whBan by mutableStateOf(true)
    var startOnOpen by mutableStateOf(false)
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
        lowMem = o.optInt("low_mem_pct", 0).toString()
        checkBan = o.optBoolean("check_ban", false)
        checkLocked = o.optBoolean("check_locked", true)
        clientHeight = o.optInt("client_height", 720)
        cardRefresh = (o.optLong("card_refresh_ms", 1000) / 1000).toString()
        liveFps = o.optInt("live_fps", 30).toString()
        clientFps = o.optInt("client_fps_cap", 0).toString()
        cardPx = o.optInt("card_picture_px", 360).toString()
        showPics = o.optBoolean("show_card_pictures", true)
        showBar = o.optBoolean("show_countdown_bar", true)
        dimClosed = o.optBoolean("dim_closed_cards", true)
        launchOrder = o.optString("launch_order", "listed")
        startDelay = o.optLong("start_delay_s", 0).toString()
        cooldown = o.optLong("rejoin_cooldown_s", 15).toString()
        wakeLock = o.optBoolean("wake_lock", true)
        whRejoin = o.optBoolean("webhook_rejoin", true)
        whBan = o.optBoolean("webhook_ban", true)
        startOnOpen = o.optBoolean("start_on_open", false)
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
            .put("low_mem_pct", i(lowMem, 0))
            .put("check_ban", checkBan)
            .put("check_locked", checkLocked)
            .put("client_height", clientHeight)
            .put("card_refresh_ms", l(cardRefresh, 1).coerceIn(0, 60) * 1000)
            .put("live_fps", i(liveFps, 30).coerceIn(1, 60))
            .put("client_fps_cap", i(clientFps, 0).coerceIn(0, 120))
            .put("card_picture_px", i(cardPx, 360).coerceIn(160, 640))
            .put("show_card_pictures", showPics)
            .put("show_countdown_bar", showBar)
            .put("dim_closed_cards", dimClosed)
            .put("launch_order", launchOrder)
            .put("start_delay_s", l(startDelay, 0).coerceIn(0, 3600))
            .put("rejoin_cooldown_s", l(cooldown, 15).coerceIn(0, 3600))
            .put("wake_lock", wakeLock)
            .put("webhook_rejoin", whRejoin)
            .put("webhook_ban", whBan)
            .put("start_on_open", startOnOpen)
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

private enum class Group(val title: String, val icon: Ico) {
    Game("Game", Ico.Gamepad),
    Clients("Clients", Ico.Grid),
    Launch("Launching", Ico.Play),
    Monitor("Monitoring", Ico.Activity),
    Discord("Discord", Ico.Bell),
    Display("Display", Ico.Phone),
    Update("Update", Ico.Download),
}

@Composable
private fun NumberRow(label: String, description: String, value: String, default: String, unit: String, onChange: (String) -> Unit) {
    SettingRow(label, description) { InlineField(value, default, suffix = unit, onChange = onChange) }
}

@Composable
private fun TextRow(label: String, description: String, value: String, hint: String, onChange: (String) -> Unit) {
    SettingRow(label, description, stack = true) {
        InlineField(value, hint, number = false, modifier = Modifier.fillMaxWidth(), onChange = onChange)
    }
}

@Composable
private fun SwitchRow(label: String, description: String, on: Boolean, onChange: (Boolean) -> Unit) {
    SettingRow(label, description, checked = on, onChange = onChange) { Switch(on) }
}

/** A row of equal choices; the picked one is lit. */
@Composable
private fun ChoiceRow(
    label: String, description: String, options: List<Pair<String, String>>, current: String,
    onPick: (String) -> Unit,
) {
    val compact = LocalWidthClass.current == WidthClass.Compact
    SettingRow(label, description, stack = compact) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            options.forEach { (value, text) ->
                val on = current == value
                FitText(
                    text, if (on) Fg else Fg2, META,
                    fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                    modifier = Modifier.clip(RoundedCornerShape(RADIUS_SM))
                        .background(if (on) Surface4 else Color.Transparent)
                        .selectable(on, role = Role.RadioButton) { onPick(value) }
                        .padding(horizontal = 10.dp, vertical = 9.dp),
                )
            }
        }
    }
}

/** Setting lines in one card, separated by hairlines. */
@Composable
private fun Rows(vararg rows: @Composable () -> Unit) {
    ListCard {
        rows.forEachIndexed { i, row ->
            row()
            if (i < rows.lastIndex) Divider()
        }
    }
}

@Composable
private fun GroupTab(group: Group, on: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Row(
        modifier.heightIn(min = 38.dp).clip(RoundedCornerShape(RADIUS_SM))
            .background(if (on) Surface4 else Color.Transparent)
            .selectable(on, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(group.icon, if (on) Accent else Fg3, 16.dp)
        Spacer(Modifier.width(9.dp))
        FitText(group.title, if (on) Fg else Fg2, BODY, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsPage(model: AppModel) {
    val ctx = LocalContext.current
    val compact = LocalWidthClass.current == WidthClass.Compact
    val scope = rememberCoroutineScope()
    val f = remember { SettingsForm() }
    var loaded by remember { mutableStateOf(false) }
    var state by remember { mutableStateOf("") }
    var edits by remember { mutableIntStateOf(0) }
    var displayBusy by remember { mutableStateOf(false) }
    var testing by remember { mutableStateOf(false) }
    var group by rememberSaveable { mutableStateOf(Group.Game) }
    val (armed, confirm) = rememberConfirm()

    fun reload() {
        scope.launch(Dispatchers.IO) {
            val o = runCatching { JSONObject(Native.configJson()) }.getOrNull()
            withContext(Dispatchers.Main) {
                if (o != null) {
                    f.load(o)
                    f.markSaved()
                }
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
        delay(400)
        val sent = f.toJson()
        val changed = f.changes()
        val err = withContext(Dispatchers.IO) { runCatching { Native.saveSettings(changed.toString()) }.getOrElse { it.message ?: "failed" } }
        if (err.isEmpty()) f.markSaved(sent)
        state = if (err.isEmpty()) "Saved" else err
    }

    // Leaving the page within those 600 ms must not lose the edit.
    DisposableEffect(Unit) {
        onDispose {
            val left = if (loaded) f.changes() else JSONObject()
            if (left.length() > 0) model.scope.launch(Dispatchers.IO) { runCatching { Native.saveSettings(left.toString()) } }
        }
    }

    val groupRows: @Composable () -> Unit = {
        when (group) {
            Group.Game -> Rows(
                { TextRow("Place ID or server link", "Where every account joins", f.place, "8304191830") { v -> edit { f.place = v } } },
                { NumberRow("Restart all clients every", "Closes and relaunches every client. 0 turns it off.", f.killAfter, "180", "min") { v -> edit { f.killAfter = v } } },
                { SwitchRow("Close clients before the first launch", "Gives monitoring a clean start", f.kills) { v -> edit { f.kills = v } } },
            )
            Group.Clients -> Rows(
                { NumberRow("Live update speed", "Seconds between card picture updates. 0 stops them.", f.cardRefresh, "1", "s") { v -> edit { f.cardRefresh = v } } },
                {
                    SettingRow("Preview frame rate", "Frames per second sent to the opened client's picture. 1 to 60.") {
                        InlineField(f.liveFps, "30", suffix = "fps") { v -> edit { f.liveFps = v.take(2) } }
                    }
                },
                {
                    SettingRow("Client FPS cap", "Caps Roblox's own frame rate through its frame flag when the client starts. 0 leaves it alone. Needs root.") {
                        InlineField(f.clientFps, "0", suffix = "fps") { v -> edit { f.clientFps = v.take(3) } }
                    }
                },
                {
                    ChoiceRow(
                        "Picture sharpness", "Width the card pictures are scaled to. Wider is sharper and heavier.",
                        listOf("240" to "240", "360" to "360", "480" to "480"), f.cardPx,
                    ) { v -> edit { f.cardPx = v } }
                },
                { SwitchRow("Show pictures on cards", "Off draws the cards as text only", f.showPics) { v -> edit { f.showPics = v } } },
                { SwitchRow("Show the countdown bar", "The line across the picture that drains", f.showBar) { v -> edit { f.showBar = v } } },
                { SwitchRow("Dim closed clients", "Cards of clients that are closed sit back", f.dimClosed) { v -> edit { f.dimClosed = v } } },
                {
                    SettingRow("Picture size", "Of each client. Smaller is lighter for the phone. Used from the next start of monitoring.", stack = compact) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            listOf(720 to "1280 × 720", 540 to "960 × 540", 360 to "640 × 360").forEach { (h, text) ->
                                val on = f.clientHeight == h
                                FitText(
                                    text, if (on) Fg else Fg2, META,
                                    fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                                    modifier = Modifier.clip(RoundedCornerShape(RADIUS_SM)).background(if (on) Surface4 else Color.Transparent)
                                        .selectable(on, role = Role.RadioButton) { edit { f.clientHeight = h } }
                                        .padding(horizontal = 10.dp, vertical = 9.dp),
                                )
                            }
                        }
                    }
                },
            )
            Group.Launch -> Rows(
                {
                    ChoiceRow(
                        "Launch order", "Which account goes first when monitoring starts",
                        listOf("listed" to "As listed", "abc" to "A to Z", "reverse" to "Reverse"), f.launchOrder,
                    ) { v -> edit { f.launchOrder = v } }
                },
                { NumberRow("Wait before the first launch", "Lets the phone settle after a fresh start", f.startDelay, "0", "s") { v -> edit { f.startDelay = v } } },
                { NumberRow("Launch timeout", "Restart a client that is not in game by then", f.timeout, "180", "s") { v -> edit { f.timeout = v } } },
                { NumberRow("Wait for the client to open", "How long its process may take to appear", f.wait, "30", "s") { v -> edit { f.wait = v } } },
                { NumberRow("Pause between accounts", "Time in game before the next account launches", f.inGameDelay, "10", "s") { v -> edit { f.inGameDelay = v } } },
            )
            Group.Monitor -> Rows(
                { NumberRow("Rejoin cooldown", "Time to wait after a failed join before trying again", f.cooldown, "15", "s") { v -> edit { f.cooldown = v } } },
                { SwitchRow("Keep the screen awake", "Holds a wake lock while monitoring", f.wakeLock) { v -> edit { f.wakeLock = v } } },
                { SwitchRow("Start monitoring when Monke opens", "Resumes monitoring by itself when the app is opened", f.startOnOpen) { v -> edit { f.startOnOpen = v } } },
                { SwitchRow("Check the executor", "Restart a client whose executor does not load in time", f.execCheck) { v -> edit { f.execCheck = v } } },
                { NumberRow("Executor wait", "Time the executor gets to load", f.execWait, "180", "s") { v -> edit { f.execWait = v } } },
                { SwitchRow("Detect bans", "Stop restarting an account banned from the experience", f.checkBan) { v -> edit { f.checkBan = v } } },
                { SwitchRow("Check for locked accounts", "Ask Roblox now and then, and stop restarting an account it locked or signed out", f.checkLocked) { v -> edit { f.checkLocked = v } } },
                { NumberRow("Teleport timeout", "Time a teleport may take", f.grace, "180", "s") { v -> edit { f.grace = v } } },
                { NumberRow("Check clients every", "", f.poll, "3", "s") { v -> edit { f.poll = v } } },
                { NumberRow("Low memory limit", "Restart a client when free RAM drops below this. 0 turns it off.", f.lowMem, "0", "%") { v -> edit { f.lowMem = v } } },
            )
            Group.Discord -> Rows(
                { TextRow("Webhook URL", "Status messages and alerts go to this channel", f.webhook, "https://discord.com/api/webhooks/…") { v -> edit { f.webhook = v } } },
                { NumberRow("Send status every", "0 turns it off", f.webhookInterval, "300", "s") { v -> edit { f.webhookInterval = v } } },
                {
                    SettingRow("Ping on ban", "Discord user ID to mention", stack = compact) {
                        InlineField(f.webhookPing, "Optional", modifier = Modifier.width(200.dp)) { v -> edit { f.webhookPing = v } }
                    }
                },
                { SwitchRow("Accounts", "The state of every account", f.whAccounts) { v -> edit { f.whAccounts = v } } },
                { SwitchRow("Phone health", "CPU, RAM, swap, disk, temperature and uptime", f.whDevice) { v -> edit { f.whDevice = v } } },
                { SwitchRow("Alerts", "A message for each rejoin and ban", f.whEvents) { v -> edit { f.whEvents = v } } },
                { SwitchRow("Rejoin alerts", "Send a message when an account rejoins", f.whRejoin) { v -> edit { f.whRejoin = v } } },
                { SwitchRow("Ban alerts", "Send a message when an account is banned", f.whBan) { v -> edit { f.whBan = v } } },
                { SwitchRow("Screenshot", "Attach the screen to messages", f.whScreenshot) { v -> edit { f.whScreenshot = v } } },
                { SwitchRow("Accounts file", "Send accounts.txt when a new account is added", f.whAccountsFile) { v -> edit { f.whAccountsFile = v } } },
                { SwitchRow("Login cookies in the accounts file", "Anyone who can read the channel can sign in with them", f.whCookies) { v -> edit { f.whCookies = v } } },
                {
                    SettingRow("Send a test message", "Posts one status message to the webhook above") {
                        GhostButton("Send test", Ico.Bell, busy = testing) {
                            testing = true
                            scope.launch(Dispatchers.IO) {
                                val err = runCatching { Native.testWebhook() }.getOrElse { it.message ?: "failed" }
                                withContext(Dispatchers.Main) {
                                    testing = false
                                    model.toast(if (err.isEmpty()) "Test message sent" else "Webhook: $err", error = err.isNotEmpty())
                                }
                            }
                        }
                    }
                },
            )
            Group.Display -> Rows(
                {
                    ChoiceRow(
                        "Orientation", "For the whole phone, including the home screen",
                        listOf("true" to "Landscape", "false" to "Portrait"), f.landscape.toString(),
                    ) { v ->
                        val on = v.toBoolean()
                        edit { f.landscape = on }
                        if (on) OrientationOverlay.show(ctx) else OrientationOverlay.hide(ctx)
                    }
                },
                { NumberRow("Width", "", f.scrW, "1600", "px") { v -> edit { f.scrW = v } } },
                { NumberRow("Height", "", f.scrH, "900", "px") { v -> edit { f.scrH = v } } },
                { NumberRow("Smallest width", "Larger values make everything smaller", f.scrDpi, "540", "dp") { v -> edit { f.scrDpi = v } } },
                {
                    SettingRow("Resolution", "Width, height and smallest width change when you apply them", stack = true) {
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
            )
            Group.Update -> VersionList(model)
        }
    }
    val defaults: @Composable () -> Unit = {
        GhostButton(if (armed == "defaults") "Tap again to restore" else "Restore defaults", Ico.Refresh, color = if (armed == "defaults") Err else Fg, modifier = Modifier.fillMaxWidth()) {
            if (!confirm("defaults")) return@GhostButton
            val d = runCatching { JSONObject(Native.defaultConfig()) }.getOrNull() ?: return@GhostButton
            val keepPlace = f.place
            edit {
                f.load(d)
                // The place is the user's own target, not a tunable default.
                if (keepPlace.isNotBlank()) f.place = keepPlace
            }
            model.toast("Defaults restored")
        }
        Spacer(Modifier.height(6.dp))
        Text("Resets every setting, including the Discord webhook. Your place ID and accounts stay.", color = Fg3, fontSize = MICRO)
    }

    Column(Modifier.fillMaxSize()) {
        PageHeader("Settings", "Changes save by themselves") {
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
        Spacer(Modifier.height(12.dp))
        if (!loaded) {
            Spinner(Fg3, 20.dp)
            return@Column
        }
        if (LocalWidthClass.current == WidthClass.Expanded) {
            Row(Modifier.weight(1f)) {
                Column(Modifier.width(180.dp).verticalScroll(rememberScrollState())) {
                    Group.entries.forEach { g -> GroupTab(g, g == group, Modifier.fillMaxWidth()) { group = g } }
                    Spacer(Modifier.height(20.dp))
                    defaults()
                }
                Spacer(Modifier.width(16.dp))
                key(group) {
                    Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                        groupRows()
                        Spacer(Modifier.height(24.dp))
                    }
                }
            }
        } else {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
                Group.entries.forEach { g -> GroupTab(g, g == group) { group = g } }
            }
            Spacer(Modifier.height(10.dp))
            key(group) {
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                    groupRows()
                    Spacer(Modifier.height(18.dp))
                    defaults()
                    Spacer(Modifier.height(24.dp))
                }
            }
        }
    }
}

/** Every version on GitHub; any of them can be installed, also an older one. */
@Composable
private fun VersionList(model: AppModel) {
    LaunchedEffect(Unit) { if (model.versions.isEmpty()) model.checkVersions() }
    val (armed, confirm) = rememberConfirm()
    val newest = model.versions.firstOrNull()
    ListCard {
        SettingRow("Monke ${model.versionName}", model.updateText) {
            if (newest != null && newest.code > model.versionCode) {
                PrimaryButton("Update to ${newest.name}", Ico.Download, danger = false, busy = model.updateBusy) { model.install(newest) }
            } else {
                GhostButton("Check for updates", Ico.Refresh, busy = model.updateBusy) { model.checkVersions() }
            }
        }
    }
    if (model.versions.isEmpty()) return
    Spacer(Modifier.height(16.dp))
    Section("All versions", "Your accounts and settings stay")
    Spacer(Modifier.height(8.dp))
    ListCard {
        model.versions.forEachIndexed { i, v ->
            val note = if (v.code < FIRST_WITH_UPDATE) "${v.notes} It can’t update itself: come back from the GitHub page.".trim() else v.notes
            SettingRow(v.name, note) {
                if (v.code == model.versionCode) {
                    StateLabel("Installed", Ok)
                } else {
                    val sure = armed == v.name
                    GhostButton(if (sure) "Sure?" else "Install", Ico.Download, color = if (sure) Err else Fg, enabled = !model.updateBusy) {
                        if (confirm(v.name)) model.install(v)
                    }
                }
            }
            if (i < model.versions.lastIndex) Divider()
        }
    }
    Spacer(Modifier.height(10.dp))
    Text("Installing closes your Roblox clients. Monke then opens again and starts monitoring.", color = Fg3, fontSize = MICRO)
}
