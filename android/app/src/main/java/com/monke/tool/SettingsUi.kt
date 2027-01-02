package com.monke.tool

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

private const val SAVING = "Saving…"
private const val SAVED = "Saved"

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
    var ramTrim by mutableStateOf(false)
    var ramTrimLevel by mutableStateOf("gentle")
    var ramTrimMb by mutableStateOf("512")
    var smartPause by mutableStateOf(true)
    var checkBan by mutableStateOf(false)
    var checkLocked by mutableStateOf(true)
    var clientHeight by mutableStateOf(360)
    var fpsCap by mutableStateOf("0")
    var cardRefresh by mutableStateOf("1000")
    var cardLive by mutableStateOf(false)
    var cardPx by mutableStateOf("240")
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
    var whAccountsEvery by mutableStateOf(false)
    var whAccountsTag by mutableStateOf("")
    var whStarted by mutableStateOf(true)
    var whStopped by mutableStateOf(true)
    var whDevice by mutableStateOf(true)
    var whEvents by mutableStateOf(true)
    var whScreenshot by mutableStateOf(true)
    var kills by mutableStateOf(true)
    var killAfter by mutableStateOf("180")
    var landscape by mutableStateOf(true)
    var scrW by mutableStateOf("1600")
    var scrH by mutableStateOf("900")
    var scrDpi by mutableStateOf("540")
    var skin by mutableStateOf(Skin())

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
        ramTrim = o.optBoolean("ram_trim", false)
        ramTrimLevel = o.optString("ram_trim_level", "gentle")
        ramTrimMb = o.optInt("ram_trim_mb", 512).toString()
        smartPause = o.optBoolean("ram_trim_smart_pause", true)
        checkBan = o.optBoolean("check_ban", false)
        checkLocked = o.optBoolean("check_locked", true)
        clientHeight = o.optInt("client_height", 360)
        fpsCap = o.optInt("client_fps_cap", 0).toString()
        cardRefresh = (o.optLong("card_refresh_ms", 1000) / 1000).toString()
        cardLive = o.optBoolean("card_live", false)
        cardPx = o.optInt("card_picture_px", 240).toString()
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
        whAccountsEvery = o.optBoolean("webhook_accounts_every", false)
        whAccountsTag = o.optString("webhook_accounts_tag", "monke-accounts")
        whStarted = o.optBoolean("webhook_started", true)
        whStopped = o.optBoolean("webhook_stopped", true)
        whDevice = o.optBoolean("webhook_device", true)
        whEvents = o.optBoolean("webhook_events", true)
        whScreenshot = o.optBoolean("webhook_screenshot", true)
        kills = o.optBoolean("kill_all_before_launch", true)
        killAfter = o.optLong("kill_all_after_min", 180).toString()
        landscape = o.optBoolean("landscape", true)
        scrW = o.optInt("screen_width", 1600).toString()
        scrH = o.optInt("screen_height", 900).toString()
        scrDpi = o.optInt("screen_dpi", 540).toString()
        skin = Skin.of(o)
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
            .put("ram_trim", ramTrim)
            .put("ram_trim_level", ramTrimLevel)
            .put("ram_trim_mb", i(ramTrimMb, 512).coerceIn(128, 16384))
            .put("ram_trim_smart_pause", smartPause)
            .put("check_ban", checkBan)
            .put("check_locked", checkLocked)
            .put("client_height", clientHeight)
            .put("client_fps_cap", i(fpsCap, 0).let { if (it <= 0) 0 else it.coerceIn(5, 240) })
            .put("card_refresh_ms", l(cardRefresh, 1).coerceIn(0, 60) * 1000)
            .put("card_live", cardLive)
            .put("card_picture_px", i(cardPx, 240).coerceIn(160, 640))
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
            .put("webhook_accounts_every", whAccountsEvery)
            .put("webhook_accounts_tag", whAccountsTag.trim())
            .put("webhook_started", whStarted)
            .put("webhook_stopped", whStopped)
            .put("webhook_device", whDevice)
            .put("webhook_events", whEvents)
            .put("webhook_screenshot", whScreenshot)
            .put("kill_all_before_launch", kills)
            .put("kill_all_after_min", l(killAfter, 180))
            .put("landscape", landscape)
            .put("screen_width", i(scrW, 0))
            .put("screen_height", i(scrH, 0))
            .put("screen_dpi", i(scrDpi, 0))
            .put("accent", skin.accent.key)
            .put("background", skin.backdrop.key)
            .put("look", skin.toJson())
    }
}

/** Runs a call of the engine that answers with an error, or nothing when it worked. */
private suspend fun errorOf(call: () -> String): String =
    withContext(Dispatchers.IO) { runCatching(call).getOrElse { it.message ?: "no reason given" } }

private enum class Group(val title: String, val icon: Ico) {
    Game("Game", Ico.Gamepad),
    Performance("Performance", Ico.Rocket),
    Launch("Launching", Ico.Play),
    Monitor("Monitoring", Ico.Activity),
    Discord("Discord", Ico.Bell),
    Display("Display", Ico.Phone),
    Look("Look", Ico.Picture),
    Security("Security", Ico.Lock),
    Update("Update", Ico.Download),
}

@Composable
internal fun NumberRow(label: String, description: String, value: String, default: String, unit: String, onChange: (String) -> Unit) {
    SettingRow(label, description) { InlineField(value, default, suffix = unit, onChange = onChange) }
}

@Composable
private fun TextRow(label: String, description: String, value: String, hint: String, onChange: (String) -> Unit) {
    SettingRow(label, description, stack = true) {
        InlineField(value, hint, number = false, modifier = Modifier.fillMaxWidth(), onChange = onChange)
    }
}

@Composable
internal fun SwitchRow(label: String, description: String, on: Boolean, onChange: (Boolean) -> Unit) {
    SettingRow(label, description, checked = on, onChange = onChange) { Switch(on) }
}

/** Beside the list only the widest window has room for a label and a wide control in one line. */
@Composable
internal fun narrow() = LocalWidthClass.current != WidthClass.Expanded

@Composable
internal fun <T> ChoiceRow(label: String, description: String, options: List<Pair<T, String>>, current: T, onPick: (T) -> Unit) {
    SettingRow(label, description, stack = narrow()) { Segments(options, current, onPick = onPick) }
}

/** Setting lines, separated by hairlines. The panel around them is the page's own. */
@Composable
internal fun Rows(vararg rows: @Composable () -> Unit) {
    val now = partsSoFar(rows.size)
    for (i in 0 until now) {
        if (i > 0) Divider()
        rows[i]()
    }
}

/** Title and, always in the same place beside it, whether the last change is saved. */
@Composable
private fun Head(state: () -> String, onReload: () -> Unit) {
    val now = state()
    PageHeader(
        "Settings", now.ifEmpty { "Changes save by themselves" },
        when (now) {
            "", SAVING -> Fg3
            SAVED -> Ok
            else -> Err
        },
    ) { GhostButton("Reload", Ico.Refresh, onClick = onReload) }
}

@Composable
private fun HeadlessSettings() {
    if (!BuildConfig.RENDER_ADAPTER_PROTOTYPE) return
    SwitchRow("Native headless", "For adapted clients. Opening the live client restores drawing; card indicators confirm actual visual skips.", RenderAdapter.enabled) { RenderAdapter.enable(it) }
    if (!RenderAdapter.enabled) return
    Divider()
    ChoiceRow("Headless startup", "Compatibility waits for an in-game monitor state and the warm-up below. Immediate uses the render-view initialization guard.",
        listOf(true to "Compatibility", false to "Immediate"), RenderAdapter.compatibility) { RenderAdapter.compatibility(it) }
    if (RenderAdapter.compatibility) {
        var seconds by remember { mutableStateOf(RenderAdapter.warmupSeconds.toString()) }
        var prepares by remember { mutableStateOf(RenderAdapter.warmupPrepares.toString()) }
        Divider()
        NumberRow("Warm-up time", "0–300 seconds. Both warm-up checks must finish before skips are requested.", seconds, "30", "s") { value ->
            seconds = value
            value.toIntOrNull()?.let { n ->
                val valid = n.coerceIn(0, 300); seconds = valid.toString()
                RenderAdapter.configureWarmup(valid, RenderAdapter.warmupPrepares)
            }
        }
        Divider()
        NumberRow("Normal prepare calls", "0–10000 normal calls during the warm-up. Skipped and historical calls do not count.", prepares, "120", "calls") { value ->
            prepares = value
            value.toIntOrNull()?.let { n ->
                val valid = n.coerceIn(0, 10_000); prepares = valid.toString()
                RenderAdapter.configureWarmup(RenderAdapter.warmupSeconds, valid)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SettingsPage(model: AppModel) {
    val ctx = LocalContext.current
    val compact = LocalWidthClass.current == WidthClass.Compact
    val narrow = narrow()
    val scope = rememberCoroutineScope()
    // Marked as saved, so a config that can't be read is never overwritten with these values.
    val f = remember { SettingsForm().apply { model.config?.let(::load); markSaved() } }
    var loaded by remember { mutableStateOf(model.config != null) }
    var state by remember { mutableStateOf("") }
    var edits by remember { mutableIntStateOf(0) }
    var displayBusy by remember { mutableStateOf(false) }
    var testing by remember { mutableStateOf(false) }
    var sendingFile by remember { mutableStateOf(false) }
    val navigation = remember(ctx) { ctx.getSharedPreferences("settings-navigation", 0) }
    var group by rememberSaveable {
        mutableStateOf(Group.entries.find { it.name == navigation.getString("section", null) } ?: Group.Game)
    }
    LaunchedEffect(group) { navigation.edit().putString("section", group.name).apply() }
    val (armed, confirm) = rememberConfirm()

    /** [first]: the page already shows what was read a moment ago, and an edit since then stays. */
    fun reload(first: Boolean = false) {
        scope.launch(Dispatchers.IO) {
            val o = model.readConfig()
            withContext(Dispatchers.Main) {
                if (first && edits > 0) return@withContext
                if (o != null) {
                    f.load(o)
                    f.markSaved()
                }
                loaded = true
                state = ""
            }
        }
    }
    LaunchedEffect(Unit) { reload(first = true) }

    // Every change saves itself 400 ms after the last edit; no Save button.
    fun edit(change: () -> Unit) {
        change()
        edits++
        state = SAVING
    }
    LaunchedEffect(edits) {
        if (!loaded || edits == 0) return@LaunchedEffect
        delay(400)
        val sent = f.toJson()
        val changed = f.changes()
        val err = errorOf { Native.saveSettings(changed.toString()) }
        if (err.isEmpty()) {
            f.markSaved(sent)
            withContext(Dispatchers.IO) { model.readConfig() }
            if (changed.has("wake_lock")) withContext(Dispatchers.IO) { MonkeService.stayAwake(ctx.applicationContext) }
        }
        state = if (err.isEmpty()) SAVED else "Not saved: $err. The next change tries again."
    }

    // Leaving the page within those 400 ms must not lose the edit.
    DisposableEffect(Unit) {
        onDispose {
            val left = if (loaded) f.changes() else JSONObject()
            if (left.length() > 0) model.scope.launch(Dispatchers.IO) {
                runCatching { Native.saveSettings(left.toString()) }
                model.readConfig()
                if (left.has("wake_lock")) MonkeService.stayAwake(ctx.applicationContext)
            }
        }
    }

    val groupRows: @Composable () -> Unit = {
        when (group) {
            Group.Game -> Rows(
                { TextRow("Place ID or server link", "Where every account joins", f.place, "8304191830") { v -> edit { f.place = v } } },
                { NumberRow("Restart all clients every", "Closes and relaunches every client. 0 turns it off.", f.killAfter, "180", "min") { v -> edit { f.killAfter = v } } },
                { SwitchRow("Close clients before the first launch", "Gives monitoring a clean start", f.kills) { v -> edit { f.kills = v } } },
            )
            Group.Performance -> {
                Rows(
                    { HeadlessSettings() },
                    {
                        SwitchRow("RAM trimming", "Ask the kernel to reclaim eligible pages from open Roblox clients. Off by default. ${MemoryTrim.status}", f.ramTrim) { v -> edit { f.ramTrim = v } }
                        if (f.ramTrim) {
                            Divider()
                            ChoiceRow("Trimming level", "Soft targets per client: Gentle 1024 MB, Balanced 768 MB, Strong 512 MB.", listOf("gentle" to "Gentle", "balanced" to "Balanced", "strong" to "Strong", "custom" to "Custom"), f.ramTrimLevel) { v -> edit { f.ramTrimLevel = v } }
                            if (f.ramTrimLevel == "custom") {
                                Divider()
                                NumberRow("RAM target per client", "Best effort, not a hard cap. The game may need more memory.", f.ramTrimMb, "512", "MB") { v -> edit { f.ramTrimMb = v } }
                            }
                            Divider()
                            SwitchRow("Smart pause", "Pause RAM trimming when the game slows down, storage is busy, or available memory is low. Game checks need fresh FPS data.", f.smartPause) { v -> edit { f.smartPause = v } }
                        }
                    },
                    { NumberRow("Client FPS cap", "For every client, at least 5. 0 is no cap of your own. Needs the executor. Used from the next start of monitoring.", f.fpsCap, "0", "FPS") { v -> edit { f.fpsCap = v } } },
                    {
                        ChoiceRow(
                            "Client screen size", "Of each client’s own screen. Smaller is lighter for the phone. Used from the next start of monitoring.",
                            listOf(720 to "1280 × 720", 540 to "960 × 540", 360 to "640 × 360"), f.clientHeight,
                        ) { v -> edit { f.clientHeight = v } }
                    },
                    {
                        SwitchRow(
                            "Live card previews",
                            "Up to 10 pictures a second, fewer when the phone is busy. Heavier for the phone. Off uses the speed below.",
                            f.cardLive,
                        ) { v -> edit { f.cardLive = v } }
                    },
                    { NumberRow("Card preview speed", if (f.cardLive) "Not used while the previews are live" else "Seconds between card picture updates. 0 stops them.", f.cardRefresh, "1", "s") { v -> edit { f.cardRefresh = v } } },
                    {
                        ChoiceRow(
                            "Card picture sharpness", "Width of the card pictures in pixels. Wider is sharper, but heavier for the phone.",
                            listOf("240" to "240", "360" to "360", "480" to "480"), f.cardPx,
                        ) { v -> edit { f.cardPx = v } }
                    },
                )
            }
            Group.Launch -> Rows(
                {
                    ChoiceRow(
                        "Launch order", "Which account goes first when monitoring starts",
                        listOf("listed" to "As listed", "abc" to "A to Z", "reverse" to "Reverse"), f.launchOrder,
                    ) { v -> edit { f.launchOrder = v } }
                },
                { NumberRow("Wait before the first launch", "Lets the phone settle after a fresh start", f.startDelay, "0", "s") { v -> edit { f.startDelay = v } } },
                { NumberRow("Launch timeout", "Restart a client that is not in game by then", f.timeout, "180", "s") { v -> edit { f.timeout = v } } },
                { NumberRow("Wait for the client to open", "How long it may take to appear after a launch", f.wait, "30", "s") { v -> edit { f.wait = v } } },
                { NumberRow("Pause between accounts", "Time in game before the next account launches", f.inGameDelay, "10", "s") { v -> edit { f.inGameDelay = v } } },
            )
            Group.Monitor -> Rows(
                { NumberRow("Rejoin cooldown", "Time to wait after a failed join before trying again", f.cooldown, "15", "s") { v -> edit { f.cooldown = v } } },
                { SwitchRow("Keep the phone awake", "Monitoring goes on while the screen is off", f.wakeLock) { v -> edit { f.wakeLock = v } } },
                { SwitchRow("Start monitoring when Monke opens", "Without a tap on Start", f.startOnOpen) { v -> edit { f.startOnOpen = v } } },
                { SwitchRow("Check the executor", "Restart a client whose executor does not load in time", f.execCheck) { v -> edit { f.execCheck = v } } },
                { NumberRow("Executor wait", "Time the executor gets to load", f.execWait, "180", "s") { v -> edit { f.execWait = v } } },
                { SwitchRow("Detect bans", "Stop restarting an account that is banned from the game", f.checkBan) { v -> edit { f.checkBan = v } } },
                { SwitchRow("Check for locked accounts", "Ask Roblox now and then, and stop restarting an account it locked or signed out", f.checkLocked) { v -> edit { f.checkLocked = v } } },
                { NumberRow("Teleport timeout", "Time a teleport may take", f.grace, "180", "s") { v -> edit { f.grace = v } } },
                { NumberRow("Check clients every", "", f.poll, "3", "s") { v -> edit { f.poll = v } } },
            )
            Group.Discord -> Rows(
                { TextRow("Webhook URL", "Status messages and alerts go to this channel", f.webhook, "https://discord.com/api/webhooks/…") { v -> edit { f.webhook = v } } },
                { NumberRow("Send status every", "0 turns it off", f.webhookInterval, "300", "s") { v -> edit { f.webhookInterval = v } } },
                {
                    SettingRow("Ping on ban", "Discord user ID to mention", stack = narrow) {
                        InlineField(f.webhookPing, "Optional", modifier = Modifier.width(200.dp)) { v -> edit { f.webhookPing = v } }
                    }
                },
                { SwitchRow("Accounts", "The state of every account", f.whAccounts) { v -> edit { f.whAccounts = v } } },
                { SwitchRow("Phone health", "CPU, RAM, swap, disk, temperature and uptime", f.whDevice) { v -> edit { f.whDevice = v } } },
                { SwitchRow("Alerts", "Main switch for rejoin, ban and locked account alerts", f.whEvents) { v -> edit { f.whEvents = v } } },
                { SwitchRow("Rejoin alerts", "When a client went offline and is restarted. Needs Alerts.", f.whRejoin) { v -> edit { f.whRejoin = v } } },
                { SwitchRow("Ban alerts", "When an account is banned from the game. Needs Alerts.", f.whBan) { v -> edit { f.whBan = v } } },
                { SwitchRow("Screenshot", "Attach the screen to messages", f.whScreenshot) { v -> edit { f.whScreenshot = v } } },
                { SwitchRow("Monitoring started", "Send a message when monitoring starts", f.whStarted) { v -> edit { f.whStarted = v } } },
                { SwitchRow("Monitoring stopped", "Send a message when monitoring stops", f.whStopped) { v -> edit { f.whStopped = v } } },
                { SwitchRow("Accounts file", "Send accounts.txt when monitoring starts and when a new account is added", f.whAccountsFile) { v -> edit { f.whAccountsFile = v } } },
                { SwitchRow("Accounts file with every status", "Keeps one message with the newest file, as often as the status", f.whAccountsEvery) { v -> edit { f.whAccountsEvery = v } } },
                {
                    SettingRow("Search word", "Written above every accounts file, to find it with Discord's search", stack = narrow) {
                        InlineField(f.whAccountsTag, "monke-accounts", number = false, modifier = Modifier.width(200.dp)) { v -> edit { f.whAccountsTag = v } }
                    }
                },
                { SwitchRow("Login cookies in the accounts file", "Anyone who can read the channel can sign in with them", f.whCookies) { v -> edit { f.whCookies = v } } },
                {
                    SettingRow("Send the accounts file", "Posts accounts.txt to the webhook now") {
                        GhostButton("Send file", Ico.Bell, busy = sendingFile) {
                            sendingFile = true
                            scope.launch {
                                val err = errorOf { Native.sendAccountsFile() }
                                sendingFile = false
                                model.toast(if (err.isEmpty()) "Accounts file sent" else "Accounts file not sent: $err", error = err.isNotEmpty())
                            }
                        }
                    }
                },
                {
                    SettingRow("Send a test message", "Posts one status message to the webhook above") {
                        GhostButton("Send test", Ico.Bell, busy = testing) {
                            testing = true
                            scope.launch {
                                val err = errorOf { Native.testWebhook() }
                                testing = false
                                model.toast(if (err.isEmpty()) "Test message sent" else "Test message not sent: $err", error = err.isNotEmpty())
                            }
                        }
                    }
                },
            )
            Group.Security -> SecuritySettings(model)
            Group.Display -> Rows(
                {
                    ChoiceRow(
                        "Orientation", "For the whole phone, including the home screen",
                        listOf(true to "Landscape", false to "Portrait"), f.landscape,
                    ) { on ->
                        edit { f.landscape = on }
                        if (on) OrientationOverlay.show(ctx) else OrientationOverlay.hide(ctx)
                    }
                },
                { NumberRow("Width", "", f.scrW, "1600", "px") { v -> edit { f.scrW = v } } },
                { NumberRow("Height", "", f.scrH, "900", "px") { v -> edit { f.scrH = v } } },
                { NumberRow("Smallest width", "Larger values make everything smaller", f.scrDpi, "540", "dp") { v -> edit { f.scrDpi = v } } },
                {
                    SettingRow("Resolution", "Width, height and smallest width change when you apply them", stack = true) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(7.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                            GhostButton("Apply display", Ico.Check, busy = displayBusy) {
                                val w = f.scrW.toIntOrNull() ?: 0
                                val h = f.scrH.toIntOrNull() ?: 0
                                val d = f.scrDpi.toIntOrNull() ?: 0
                                displayBusy = true
                                model.scope.launch {
                                    val err = errorOf { Native.applyDisplay(w, h, d) }
                                    displayBusy = false
                                    if (err.isEmpty()) model.toast("Display set to ${w} × $h") else model.toast("Display not changed: $err", error = true)
                                }
                            }
                            GhostButton("Reset display", Ico.Rotate, enabled = !displayBusy) {
                                displayBusy = true
                                edit {
                                    f.scrW = "0"
                                    f.scrH = "0"
                                    f.scrDpi = "0"
                                }
                                val none = JSONObject().put("screen_width", 0).put("screen_height", 0).put("screen_dpi", 0)
                                model.scope.launch {
                                    // Saved first: Monke puts the saved size back whenever it opens.
                                    val err = errorOf { Native.saveSettings(none.toString()) }.ifEmpty { errorOf { Native.resetDisplay() } }
                                    displayBusy = false
                                    if (err.isEmpty()) model.toast("Display reset") else model.toast("Display not reset: $err", error = true)
                                }
                            }
                        }
                    }
                },
            )
            Group.Look -> LookSettings(model, f.skin, { v ->
                edit { f.skin = v }
                Style.pick(v)
            }) {
                SwitchRow("Pictures on cards", "Off shows the cards as text only", f.showPics) { v -> edit { f.showPics = v } }
                Divider()
                SwitchRow("Countdown bar", "The line along the lower edge of a picture", f.showBar) { v -> edit { f.showBar = v } }
                Divider()
                SwitchRow("Dim closed clients", "Cards of closed clients are darker", f.dimClosed) { v -> edit { f.dimClosed = v } }
            }
            Group.Update -> VersionList(model)
        }
    }
    val defaults: @Composable () -> Unit = {
        GhostButton(if (armed == "defaults") "Restore all?" else "Restore defaults", Ico.Refresh, color = if (armed == "defaults") Err else Fg, modifier = Modifier.fillMaxWidth()) {
            if (!confirm("defaults")) return@GhostButton
            val d = runCatching { JSONObject(Native.defaultConfig()) }.getOrNull() ?: return@GhostButton
            // The person's own things are no defaults to tune.
            val (place, webhook, ping) = Triple(f.place, f.webhook, f.webhookPing)
            val skin = f.skin
            edit {
                f.load(d)
                if (place.isNotBlank()) f.place = place
                f.webhook = webhook
                f.webhookPing = ping
                f.skin = skin
            }
            if (f.landscape) OrientationOverlay.show(ctx) else OrientationOverlay.hide(ctx)
            model.toast("Defaults restored")
        }
        Spacer(Modifier.height(3.dp))
        Text("Place, webhook, look and accounts stay.", Modifier.padding(horizontal = 6.dp), color = Fg3, fontSize = MICRO)
    }

    Column(Modifier.fillMaxSize()) {
        Head({ state }) { reload() }
        Spacer(Modifier.height(10.dp))
        if (!loaded) {
            Spinner(Fg3, 20.dp)
            return@Column
        }
        TwoPanes(186.dp, list = {
            Group.entries.forEach { g ->
                PaneRow(g.title, g == group, if (compact) Modifier else Modifier.fillMaxWidth(), g.icon) { group = g }
            }
            if (!compact) {
                Spacer(Modifier.height(4.dp))
                defaults()
            } else if (group != Group.Look && group != Group.Update && group != Group.Security) defaults()
        }, shown = group, framed = group != Group.Look && group != Group.Update) { groupRows() }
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
    Section("All versions", "Your accounts and settings stay. Before 0.15.0 they are not encrypted and no password is asked.")
    Spacer(Modifier.height(8.dp))
    ListCard {
        val now = partsSoFar(model.versions.size)
        model.versions.take(now).forEachIndexed { i, v ->
            val note = if (v.code < FIRST_WITH_UPDATE) "${v.notes} It can’t update itself. To come back, install Monke from its GitHub page.".trim() else v.notes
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
            if (i < now - 1) Divider()
        }
    }
    Spacer(Modifier.height(10.dp))
    Text("Installing closes your Roblox clients. Monke then opens again and starts monitoring.", color = Fg3, fontSize = MICRO)
}
