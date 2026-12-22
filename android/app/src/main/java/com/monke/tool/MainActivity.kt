package com.monke.tool

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Fire-and-forget shell work; never block the UI thread. */
private fun bg(f: () -> Unit) { Thread { runCatching(f) }.apply { isDaemon = true }.start() }

private fun hasOverlayPermission(ctx: android.content.Context): Boolean =
    runCatching { android.provider.Settings.canDrawOverlays(ctx) }.getOrDefault(false)

private fun hasUsageAccess(ctx: android.content.Context): Boolean = runCatching {
    val ops = ctx.getSystemService(android.content.Context.APP_OPS_SERVICE) as android.app.AppOpsManager
    val mode = if (android.os.Build.VERSION.SDK_INT >= 29) {
        ops.unsafeCheckOpNoThrow(android.app.AppOpsManager.OPSTR_GET_USAGE_STATS, android.os.Process.myUid(), ctx.packageName)
    } else {
        ops.checkOpNoThrow(android.app.AppOpsManager.OPSTR_GET_USAGE_STATS, android.os.Process.myUid(), ctx.packageName)
    }
    mode == android.app.AppOpsManager.MODE_ALLOWED
}.getOrDefault(false)

// ---- RoALT-derived design tokens (same values as the egui build) ----------
private val Ground = Color(0xFF0A0A0A)
private val Surface1 = Color(0xFF121212)
private val Surface2 = Color(0xFF191919)
private val Surface3 = Color(0xFF222222)
private val Fg = Color(0xFFEDEDED)
private val Fg2 = Color(0xFFB0B0B0)
private val Fg3 = Color(0xFF949494)
private val Accent = Color(0xFFF5F5F5)
private val OnAccent = Color(0xFF0A0A0A)
private val Ok = Color(0xFF4ADE80)
private val Warn = Color(0xFFFBBF24)
private val Err = Color(0xFFF87171)
private val Info = Color(0xFF60A5FA)

private const val NAV_W = 228
private val RADIUS = 16.dp
private val RADIUS_SM = 12.dp
private val RADIUS_PILL = 6.dp

private val MICRO = 11.sp
private val META = 12.sp
private val BODY = 13.sp
private val SUBTITLE = 15.sp
private val TITLE = 22.sp
private val METRIC = 28.sp

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Native.load()
        OrientationOverlay.applyFromConfig(this)
        bg { runCatching { Native.ensureDisplay() } }
        setContent { MonkeTheme { App() } }
    }

    override fun onResume() {
        super.onResume()
        // Re-apply after returning from the overlay permission screen.
        OrientationOverlay.applyFromConfig(this)
    }
}

// ---- Model ---------------------------------------------------------------
private data class Stat(val online: Int, val total: Int, val rejoins: Int, val running: Boolean, val uptimeSecs: Int = 0)
private data class Acc(val user: String, val status: String, val uptime: String, val pkg: String, val exec: String = "", val timer: String = "")
private data class Tel(
    val avg: Int, val peak: Int, val used: Int, val total: Int,
    val load: Float, val diskUsed: Float, val diskTotal: Float, val clients: Int,
)
private data class LogLine(val at: String, val level: String, val msg: String)
private data class LiveTel(val usedMb: Int, val totalMb: Int, val ramPct10: Int, val cpuPct: Int)
/// Countdown anchored to the last timer value the engine sent; the UI ticks it
/// locally every 250 ms so it counts down smoothly instead of jumping every poll.
private data class TimerBase(val kind: String, val secs: Int, val at: Long)

private fun readLiveTel(): LiveTel {
    val p = runCatching { Native.liveTelemetry() }.getOrDefault("0|0|0|0").split("|")
    fun n(i: Int) = p.getOrNull(i)?.trim()?.toIntOrNull() ?: 0
    return LiveTel(n(0), n(1), n(2), n(3))
}

private fun readStat(): Stat {
    val p = runCatching { Native.status() }.getOrDefault("0|0|0|0|0")
        .split("|").mapNotNull { it.trim().toIntOrNull() }
    return if (p.size >= 4) Stat(p[0], p[1], p[2], p[3] == 1, p.getOrNull(4) ?: 0) else Stat(0, 0, 0, false)
}

/// Monitoring session uptime label: 1h 2m / 5m 12s / 12s.
private fun fmtSession(secs: Int): String {
    val s = secs.coerceAtLeast(0)
    val h = s / 3600
    val m = (s % 3600) / 60
    val r = s % 60
    return when {
        h > 0 -> "${h}h ${m}m"
        m > 0 -> "${m}m ${r}s"
        else -> "${r}s"
    }
}

private fun readAccounts(): List<Acc> =
    runCatching { Native.accounts() }.getOrDefault("")
        .split('\u001e').filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split('\u001f')
            if (f.size >= 4) Acc(f[0], f[1], f[2], f[3], f.getOrNull(4)?.trim().orEmpty(), f.getOrNull(5)?.trim().orEmpty()) else null
        }

private fun readTel(): Tel {
    val p = runCatching { Native.telemetry() }.getOrDefault("0|0|0|0|0|0|0|0").split("|")
    fun n(i: Int) = p.getOrNull(i)?.trim()?.toFloatOrNull() ?: 0f
    return Tel(n(0).toInt(), n(1).toInt(), n(2).toInt(), n(3).toInt(), n(4), n(5), n(6), n(7).toInt())
}

private fun readLogs(): List<LogLine> =
    runCatching { Native.logs() }.getOrDefault("")
        .split('\u001e').filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split('\u001f')
            if (f.size >= 3) LogLine(f[0], f[1], f[2]) else null
        }

private fun statusColor(status: String): Color = when {
    status.contains("teleport", true) -> Info
    status.contains("background", true) -> Warn
    status.contains("game", true) -> Ok
    status.contains("launch", true) || status.contains("restart", true) -> Info
    status.contains("disconnect", true) || status.contains("menu", true) -> Warn
    status.contains("offline", true) ||
        status.contains("fail", true) ||
        status.contains("dead", true) ||
        status.contains("error", true) -> Err
    else -> Fg3
}

// ---- Theme ---------------------------------------------------------------
@Composable
private fun MonkeTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            background = Ground, surface = Surface1, primary = Accent,
            onPrimary = OnAccent, onBackground = Fg, onSurface = Fg,
        ),
        content = content,
    )
}

private enum class Tab(val label: String) { Home("Home"), Accounts("Accounts"), Settings("Settings"), Activity("Activity") }

@Composable
private fun App() {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var tab by remember { mutableStateOf(Tab.Home) }
    var st by remember { mutableStateOf(readStat()) }
    var accs by remember { mutableStateOf(readAccounts()) }
    var liveTel by remember { mutableStateOf(readLiveTel()) }
    var logs by remember { mutableStateOf(readLogs()) }
    var execCheck by remember { mutableStateOf(true) }
    var navCollapsed by remember { mutableStateOf(false) }
    var timerBases by remember { mutableStateOf<Map<String, TimerBase>>(emptyMap()) }
    var uiNow by remember { mutableStateOf(android.os.SystemClock.elapsedRealtime()) }
    // Instant Start/Stop feedback: the button flips immediately while the
    // engine thread starts or stops in the background.
    var optimisticRunning by remember { mutableStateOf<Pair<Boolean, Long>?>(null) }
    // Permission / root status shown as banners on the dashboard.
    var overlayOk by remember { mutableStateOf(true) }
    var usageOk by remember { mutableStateOf(true) }
    var rootMsg by remember { mutableStateOf("") }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                val o = hasOverlayPermission(ctx)
                val u = hasUsageAccess(ctx)
                val r = runCatching { Native.rootStatus() }.getOrDefault("")
                withContext(Dispatchers.Main) {
                    overlayOk = o
                    usageOk = u
                    rootMsg = r
                }
                delay(2_000)
            }
        }
    }

    // Local 250 ms ticker: recomposes the rows so countdowns run live between
    // engine polls (the engine still drives the authoritative value).
    LaunchedEffect(Unit) {
        while (true) {
            delay(250)
            uiNow = android.os.SystemClock.elapsedRealtime()
        }
    }

    // JNI calls hit a root shell, so poll off the main thread; the snapshot is
    // handed back to the composition as state.
    // RAM / CPU every 0.5 s on the dashboard (no shell, reads /proc).
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            while (true) {
                val lt = readLiveTel()
                withContext(Dispatchers.Main) { liveTel = lt }
                delay(500)
            }
        }
    }

    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            var tick = 0
            var lastRaw = HashMap<String, String>()
            var bases = HashMap<String, TimerBase>()
            while (true) {
                if (tick % 10 == 0) runCatching { Native.syncAccounts() }
                val s0 = readStat()
                val a0 = readAccounts()
                val l0 = readLogs()
                val ec0 = runCatching {
                    org.json.JSONObject(Native.configJson()).optBoolean("exec_check", true)
                }.getOrDefault(true)
                val nb = HashMap<String, TimerBase>()
                val now = android.os.SystemClock.elapsedRealtime()
                val validUsers = a0.map { it.user }.toSet()
                bases.keys.retainAll(validUsers)
                for (a in a0) {
                    if (a.timer.isNotEmpty()) {
                        val secs = Regex("([0-9]+)s").find(a.timer)?.groupValues?.get(1)?.toIntOrNull()
                        val kind = if (a.timer.startsWith("exec")) "exec" else a.timer.substringBefore(' ')
                        val prev = bases[a.user]
                        if (secs != null) {
                            if (prev != null && prev.kind == kind) {
                                val remaining = ((prev.at + prev.secs * 1000L - now).coerceAtLeast(0L) / 1000L).toInt()
                                // Keep the smooth local anchor unless the engine
                                // value jumped materially (new session/timer); this
                                // stops the pill timer flickering on every poll.
                                if (kotlin.math.abs(secs - remaining) <= 4) {
                                    nb[a.user] = prev
                                } else {
                                    nb[a.user] = TimerBase(kind, secs, now)
                                }
                            } else {
                                nb[a.user] = TimerBase(kind, secs, now)
                            }
                        }
                        lastRaw[a.user] = a.timer
                    } else {
                        lastRaw.remove(a.user)
                    }
                }
                bases = nb
                withContext(Dispatchers.Main) {
                    st = s0
                    accs = a0
                    logs = l0
                    execCheck = ec0
                    timerBases = nb
                    uiNow = now
                }
                tick++
                delay(1_000)
            }
        }
    }

    val optAge = optimisticRunning?.let { android.os.SystemClock.elapsedRealtime() - it.second }
    val runningUi = if (optimisticRunning != null && optAge != null && optAge < 5000) {
        optimisticRunning!!.first
    } else {
        st.running
    }
    val stUi = if (runningUi != st.running) {
        st.copy(running = runningUi, uptimeSecs = if (runningUi) 0 else st.uptimeSecs)
    } else {
        st
    }
    Surface(color = Ground, modifier = Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxSize()) {
            Sidebar(tab, stUi.running, stUi.uptimeSecs, navCollapsed, { navCollapsed = it }) { tab = it }
            Box(Modifier.fillMaxSize().padding(start = 24.dp, end = 24.dp, top = 18.dp, bottom = 20.dp)) {
                when (tab) {
                    Tab.Home -> Dashboard(
                        stUi, accs, liveTel, execCheck, timerBases, uiNow,
                        overlayOk, usageOk, rootMsg,
                        onRetryRoot = {
                            Thread {
                                val r = runCatching { Native.reprobeRoot() }.getOrDefault("")
                                android.os.Handler(android.os.Looper.getMainLooper()).post { rootMsg = r }
                            }.apply { isDaemon = true }.start()
                        },
                    ) {
                        val target = !stUi.running
                        optimisticRunning = target to android.os.SystemClock.elapsedRealtime()
                        if (target) MonkeService.start(ctx) else MonkeService.stop(ctx)
                        st = readStat()
                    }
                    Tab.Accounts -> AccountsPage(accs, execCheck, timerBases, uiNow) { accs = readAccounts(); st = readStat() }
                    Tab.Settings -> SettingsPage()
                    Tab.Activity -> ActivityPage(logs)
                }
            }
        }
    }
}

@Composable
private fun Sidebar(selected: Tab, running: Boolean, uptimeSecs: Int, collapsed: Boolean, onToggle: (Boolean) -> Unit, onSelect: (Tab) -> Unit) {
    val width = if (collapsed) 64.dp else NAV_W.dp
    Column(Modifier.width(width).fillMaxHeight().background(Surface1).padding(horizontal = if (collapsed) 6.dp else 12.dp, vertical = 14.dp)) {
        // Collapse / expand button
        Box(
            Modifier.fillMaxWidth().height(34.dp)
                .background(Surface2, RoundedCornerShape(RADIUS_SM))
                .clickable { onToggle(!collapsed) },
            contentAlignment = Alignment.Center,
        ) {
            Canvas(Modifier.size(20.dp)) {
                val s = size.minDimension
                val st = Stroke(width = s * 0.09f, cap = StrokeCap.Round, join = androidx.compose.ui.graphics.StrokeJoin.Round)
                // Sidebar panel frame + inner divider
                drawRoundRect(
                    color = Fg2,
                    topLeft = Offset(s * 0.08f, s * 0.16f),
                    size = Size(s * 0.84f, s * 0.68f),
                    cornerRadius = androidx.compose.ui.geometry.CornerRadius(s * 0.10f),
                    style = st,
                )
                drawLine(Fg2, Offset(s * 0.38f, s * 0.16f), Offset(s * 0.38f, s * 0.84f), s * 0.09f, StrokeCap.Round)
                // Chevron: points left to collapse, right to expand
                val cx = s * 0.63f
                val dir = if (collapsed) 1f else -1f
                drawLine(Fg, Offset(cx + dir * -s * 0.08f, s * 0.34f), Offset(cx + dir * s * 0.08f, s * 0.50f), s * 0.10f, StrokeCap.Round)
                drawLine(Fg, Offset(cx + dir * s * 0.08f, s * 0.50f), Offset(cx + dir * -s * 0.08f, s * 0.66f), s * 0.10f, StrokeCap.Round)
            }
        }
        Spacer(Modifier.height(8.dp))
        Tab.entries.forEach { t ->
            val on = t == selected
            Row(
                Modifier.fillMaxWidth().height(38.dp)
                    .background(if (on) Surface3 else Color.Transparent, RoundedCornerShape(RADIUS_SM))
                    .clickable { onSelect(t) }.padding(horizontal = if (collapsed) 0.dp else 10.dp),
                horizontalArrangement = if (collapsed) Arrangement.Center else Arrangement.Start,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                NavIcon(t, if (on) Fg else Fg3)
                if (!collapsed) {
                    Spacer(Modifier.width(10.dp))
                    Text(
                        t.label,
                        color = if (on) Fg else Fg2,
                        fontSize = BODY,
                        fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                        maxLines = 1,
                    )
                }
            }
            Spacer(Modifier.height(3.dp))
        }
        Spacer(Modifier.weight(1f))
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = if (collapsed) Arrangement.Center else Arrangement.Start,
            modifier = Modifier.fillMaxWidth().padding(if (collapsed) 4.dp else 10.dp),
        ) {
            Dot(if (running) Ok else Fg3)
            if (!collapsed) {
                Spacer(Modifier.width(8.dp))
                Text(if (running) "monitoring · ${fmtSession(uptimeSecs)}" else "idle", color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

@Composable
private fun NavIcon(tab: Tab, tint: Color) {
    Canvas(Modifier.size(18.dp)) {
        val s = size.minDimension
        val stroke = Stroke(width = s * 0.10f, cap = StrokeCap.Round)
        when (tab) {
            Tab.Home -> drawPath(
                Path().apply {
                    moveTo(s * 0.18f, s * 0.48f); lineTo(s * 0.5f, s * 0.18f); lineTo(s * 0.82f, s * 0.48f)
                    lineTo(s * 0.82f, s * 0.82f); lineTo(s * 0.18f, s * 0.82f); close()
                }, tint, style = stroke,
            )
            Tab.Accounts -> {
                drawCircle(tint, s * 0.16f, Offset(s * 0.5f, s * 0.34f), style = stroke)
                drawArc(tint, 20f, 140f, false, Offset(s * 0.2f, s * 0.48f), Size(s * 0.6f, s * 0.46f), style = stroke)
            }
            Tab.Settings -> for (i in 0..2) {
                val y = s * (0.28f + i * 0.22f)
                drawLine(tint, Offset(s * 0.18f, y), Offset(s * 0.82f, y), s * 0.10f, StrokeCap.Round)
                drawCircle(tint, s * 0.075f, Offset(s * (0.36f + i * 0.14f), y))
            }
            Tab.Activity -> drawPath(
                Path().apply {
                    moveTo(s * 0.16f, s * 0.6f); lineTo(s * 0.34f, s * 0.6f); lineTo(s * 0.44f, s * 0.3f)
                    lineTo(s * 0.56f, s * 0.74f); lineTo(s * 0.66f, s * 0.5f); lineTo(s * 0.84f, s * 0.5f)
                }, tint, style = stroke,
            )
        }
    }
}

// ---- Dashboard -----------------------------------------------------------
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Dashboard(
    st: Stat, accs: List<Acc>, live: LiveTel, execCheck: Boolean,
    timerBases: Map<String, TimerBase>, uiNow: Long,
    overlayOk: Boolean, usageOk: Boolean, rootMsg: String,
    onRetryRoot: () -> Unit, onToggle: () -> Unit,
) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Brand()
        Spacer(Modifier.height(16.dp))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("Dashboard", color = Fg, fontSize = TITLE, fontWeight = FontWeight.Bold)
            if (st.running) {
                Spacer(Modifier.width(10.dp))
                Pill("up ${fmtSession(st.uptimeSecs)}", Fg2)
            }
            Spacer(Modifier.weight(1f))
            PrimaryButton(if (st.running) "Stop monitoring" else "Start monitoring", st.running, onToggle)
        }
        Spacer(Modifier.height(16.dp))

        val rootOk = rootMsg.startsWith("root via")
        if (!rootOk) {
            PermissionBanner(
                Err,
                "Root access required",
                "Monke needs root to launch clients, read logs and switch apps. Grant root to Monke Tool in " +
                    "your root manager / VSPhone root setting, then retry." +
                    if (rootMsg.isNotBlank()) "\n${rootMsg}" else "",
                "Retry root",
                onRetryRoot,
            )
            Spacer(Modifier.height(12.dp))
        }
        if (!overlayOk) {
            PermissionBanner(
                Warn,
                "Overlay permission needed",
                "Lets Monke draw over Roblox clients and manage floating windows.",
                "Grant overlay access",
            ) {
                val i = android.content.Intent(
                    android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                    android.net.Uri.parse("package:${ctx.packageName}"),
                ).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
                runCatching { ctx.startActivity(i) }
            }
            Spacer(Modifier.height(12.dp))
        }
        if (!usageOk) {
            PermissionBanner(
                Warn,
                "Usage access needed",
                "Lets Monke see which app is on screen (foreground checks and focus guard).",
                "Grant usage access",
            ) {
                val i = android.content.Intent(android.provider.Settings.ACTION_USAGE_ACCESS_SETTINGS)
                    .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
                runCatching { ctx.startActivity(i) }
            }
            Spacer(Modifier.height(12.dp))
        }

        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Kpi("Accounts online", "${st.online}/${st.total}", "${st.rejoins} rejoins", Modifier.weight(1f))
            Kpi("RAM usage", "%.1f%%".format(live.ramPct10 / 10.0), "${live.usedMb} / ${live.totalMb} MB", Modifier.weight(1f))
            Kpi("CPU usage", "${live.cpuPct}%", "live · 0.5s", Modifier.weight(1f))
        }

        Spacer(Modifier.height(20.dp))
        Section("Accounts", "${st.online} of ${st.total} online")
        Spacer(Modifier.height(10.dp))
        if (accs.isEmpty()) {
            Card {
                Text("No accounts yet", color = Fg2, fontSize = BODY)
                Spacer(Modifier.height(3.dp))
                Text("Open Accounts and scan this phone to add your clients.", color = Fg3, fontSize = META)
            }
        } else {
            ListCard {
                accs.forEachIndexed { i, a ->
                    AccountRow(a, actions = true, execCheck = execCheck, timerBase = timerBases[a.user], nowMs = uiNow)
                    if (i < accs.lastIndex) Divider()
                }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

@Composable
private fun Spark(label: String, value: Float, max: Float, caption: String, modifier: Modifier = Modifier) {
    Column(modifier) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, color = Fg3, fontSize = MICRO)
            Spacer(Modifier.weight(1f))
            Text(caption, color = Fg2, fontSize = MICRO)
        }
        Spacer(Modifier.height(8.dp))
        Canvas(Modifier.fillMaxWidth().height(56.dp)) {
            val h = size.height
            for (i in 1..3) {
                val y = h * i / 4f
                drawLine(Surface3, Offset(0f, y), Offset(size.width, y), 1f)
            }
            val frac = (value / max).coerceIn(0.03f, 1f)
            val y = h * (1f - frac)
            drawPath(
                Path().apply {
                    moveTo(0f, h); lineTo(0f, y); lineTo(size.width, y); lineTo(size.width, h); close()
                },
                Accent.copy(alpha = 0.08f),
            )
            drawLine(Accent, Offset(0f, y), Offset(size.width, y), 2f, StrokeCap.Round)
        }
    }
}

// ---- Accounts ------------------------------------------------------------
@Composable
private fun AccountsPage(accs: List<Acc>, execCheck: Boolean, timerBases: Map<String, TimerBase>, uiNow: Long, onChanged: () -> Unit) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var found by remember { mutableStateOf<List<Acc>>(emptyList()) }
    var busy by remember { mutableStateOf(false) }
    var loggingOutAll by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf("") }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Brand()
        Spacer(Modifier.height(16.dp))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("Accounts", color = Fg, fontSize = TITLE, fontWeight = FontWeight.Bold)
            Spacer(Modifier.weight(1f))
            GhostButton(if (busy) "Scanning…" else "Scan this phone") {
                busy = true
                message = ""
                Thread {
                    val res = runCatching { Native.detectAccounts() }.getOrDefault("")
                    val list = res.split('\u001e').filter { it.isNotBlank() }.mapNotNull { rec ->
                        val f = rec.split('\u001f')
                        if (f.size >= 3) Acc(f[0], "Available", "", f[2]) else null
                    }
                    android.os.Handler(ctx.mainLooper).post {
                        found = list
                        busy = false
                        message = if (list.isEmpty()) "No signed-in Roblox client found" else ""
                        onChanged()
                    }
                }.start()
            }
            Spacer(Modifier.width(8.dp))
            GhostButton(if (loggingOutAll) "Logging out…" else "Logout all") {
                if (!loggingOutAll) {
                    loggingOutAll = true
                    message = ""
                    Thread {
                        val err = runCatching { Native.logoutAllAccounts() }.getOrDefault("")
                        android.os.Handler(ctx.mainLooper).post {
                            loggingOutAll = false
                            found = emptyList()
                            message = if (err.isNotBlank()) "Logout failed: $err" else "All clients logged out"
                            onChanged()
                        }
                    }.start()
                }
            }
        }
        Spacer(Modifier.height(14.dp))

        if (message.isNotEmpty()) {
            Text(message, color = Warn, fontSize = META)
            Spacer(Modifier.height(10.dp))
        }

        Section("Configured", "${accs.size} account(s)")
        Spacer(Modifier.height(10.dp))
        if (accs.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("Nothing configured yet", color = Fg2, fontSize = BODY)
                Spacer(Modifier.height(3.dp))
                Text("Scan the phone, then add the accounts it finds.", color = Fg3, fontSize = META)
            }
        } else {
            ListCard {
                accs.forEachIndexed { i, a ->
                    AccountRow(
                        a, actions = true, execCheck = execCheck,
                        timerBase = timerBases[a.user], nowMs = uiNow,
                        onLogout = {
                            bg {
                                val err = runCatching { Native.logoutAccount(a.user) }.getOrDefault("")
                                android.os.Handler(android.os.Looper.getMainLooper()).post {
                                    if (err.isNotBlank()) message = "Logout failed: $err"
                                    onChanged()
                                }
                            }
                        },
                        onDelete = {
                            bg {
                                runCatching { Native.deleteAccount(a.user) }
                                android.os.Handler(android.os.Looper.getMainLooper()).post { onChanged() }
                            }
                        },
                    )
                    if (i < accs.lastIndex) Divider()
                }
            }
        }

        if (found.isNotEmpty()) {
            Spacer(Modifier.height(18.dp))
            Section("Found on this phone", "${found.size} client(s)")
            Spacer(Modifier.height(10.dp))
            ListCard {
                found.forEachIndexed { i, f ->
                    FoundRow(f) {
                        runCatching { addAccount(f.user, f.pkg) }
                        onChanged()
                    }
                    if (i < found.lastIndex) Divider()
                }
            }
        }
        Spacer(Modifier.height(20.dp))
    }
}

/** Adds an account to the saved config, keeping every other field intact. */
private fun addAccount(user: String, pkg: String): Boolean {
    val raw = Native.configJson()
    val obj = JSONObject(raw)
    val arr = obj.optJSONArray("accounts") ?: org.json.JSONArray().also { obj.put("accounts", it) }
    for (i in 0 until arr.length()) {
        if (arr.optJSONObject(i)?.optString("username") == user) return false
    }
    arr.put(
        JSONObject()
            .put("username", user)
            .put("user_id", "")
            .put("package", pkg)
            .put("server", "")
            .put("pad_code", "local"),
    )
    return Native.saveConfig(obj.toString()).isEmpty()
}

// ---- Settings ------------------------------------------------------------
/**
 * The whole tunable config, matching what the Rust engine actually reads.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SettingsPage() {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var loaded by remember { mutableStateOf(false) }
    var place by remember { mutableStateOf("8304191830") }
    var timeout by remember { mutableStateOf("180") }
    var wait by remember { mutableStateOf("30") }
    var inGameDelay by remember { mutableStateOf("10") }
    var poll by remember { mutableStateOf("3") }
    var grace by remember { mutableStateOf("180") }
    var execWait by remember { mutableStateOf("180") }
    var execCheck by remember { mutableStateOf(true) }
    var failures by remember { mutableStateOf("5") }
    var lowMem by remember { mutableStateOf("8") }
    var focusGuard by remember { mutableStateOf(true) }
    var checkBan by remember { mutableStateOf(true) }
    var webhook by remember { mutableStateOf("") }
    var webhookInterval by remember { mutableStateOf("300") }
    var webhookPing by remember { mutableStateOf("") }
    var whAccounts by remember { mutableStateOf(true) }
    var whCookies by remember { mutableStateOf(true) }
    var whAccountsFile by remember { mutableStateOf(true) }
    var whDevice by remember { mutableStateOf(true) }
    var whEvents by remember { mutableStateOf(true) }
    var whScreenshot by remember { mutableStateOf(true) }
    var kills by remember { mutableStateOf(true) }
    var killAfter by remember { mutableStateOf("180") }
    var landscape by remember { mutableStateOf(true) }
    var scrW by remember { mutableStateOf("1600") }
    var scrH by remember { mutableStateOf("900") }
    var scrDpi by remember { mutableStateOf("540") }
    var saved by remember { mutableStateOf("") }

    fun reload() {
        runCatching {
            val o = JSONObject(Native.configJson())
            place = o.optString("default_server", "8304191830")
            timeout = o.optInt("launch_timeout", 180).toString()
            wait = o.optInt("launch_wait_s", 30).toString()
            inGameDelay = o.optInt("launch_in_game_delay_s", 10).toString()
            poll = o.optInt("poll_secs", 3).toString()
            grace = o.optInt("teleport_grace_s", 180).toString()
            execWait = o.optInt("exec_wait_s", 180).toString()
            execCheck = o.optBoolean("exec_check", true)
            failures = o.optInt("max_failures", 5).toString()
            lowMem = o.optInt("low_mem_pct", 8).toString()
            focusGuard = o.optBoolean("focus_guard", true)
            checkBan = o.optBoolean("check_ban", true)
            webhook = o.optString("webhook_url", "")
            webhookInterval = o.optInt("webhook_interval_s", 300).toString()
            webhookPing = o.optString("webhook_ping", "")
            whAccounts = o.optBoolean("webhook_accounts", true)
            whCookies = o.optBoolean("webhook_cookies", true)
            whAccountsFile = o.optBoolean("webhook_accounts_file", true)
            whDevice = o.optBoolean("webhook_device", true)
            whEvents = o.optBoolean("webhook_events", true)
            whScreenshot = o.optBoolean("webhook_screenshot", true)
            kills = o.optBoolean("kill_all_before_launch", true)
            killAfter = o.optInt("kill_all_after_min", 180).toString()
            landscape = o.optBoolean("landscape", true)
            scrW = o.optInt("screen_width", 1600).toString()
            scrH = o.optInt("screen_height", 900).toString()
            scrDpi = o.optInt("screen_dpi", 540).toString()
        }
        loaded = true
    }

    LaunchedEffect(Unit) { if (!loaded) reload() }

    fun snapshot(): JSONObject {
        val o = JSONObject(Native.configJson())
        o.put("default_server", place.trim())
        o.put("launch_timeout", timeout.trim().toLongOrNull() ?: 180L)
        o.put("launch_wait_s", wait.trim().toIntOrNull() ?: 30)
        o.put("launch_in_game_delay_s", inGameDelay.trim().toLongOrNull() ?: 10L)
        o.put("poll_secs", poll.trim().toLongOrNull() ?: 3L)
        o.put("teleport_grace_s", grace.trim().toLongOrNull() ?: 180L)
        o.put("exec_wait_s", execWait.trim().toLongOrNull() ?: 180L)
        o.put("exec_check", execCheck)
        o.put("max_failures", failures.trim().toIntOrNull() ?: 5)
        o.put("low_mem_pct", lowMem.trim().toIntOrNull() ?: 8)
        o.put("focus_guard", focusGuard)
        o.put("check_ban", checkBan)
        o.put("webhook_url", webhook.trim())
        o.put("webhook_interval_s", webhookInterval.trim().toLongOrNull() ?: 300L)
        o.put("webhook_ping", webhookPing.trim())
        o.put("webhook_accounts", whAccounts)
        o.put("webhook_cookies", whCookies)
        o.put("webhook_accounts_file", whAccountsFile)
        o.put("webhook_device", whDevice)
        o.put("webhook_events", whEvents)
        o.put("webhook_screenshot", whScreenshot)
        o.put("kill_all_before_launch", kills)
        o.put("kill_all_after_min", killAfter.trim().toLongOrNull() ?: 180L)
        o.put("landscape", landscape)
        o.put("screen_width", scrW.trim().toIntOrNull() ?: 0)
        o.put("screen_height", scrH.trim().toIntOrNull() ?: 0)
        o.put("screen_dpi", scrDpi.trim().toIntOrNull() ?: 0)
        return o
    }

    // Every change saves itself; no Save button to forget to press.
    LaunchedEffect(
        loaded, place, timeout, wait, inGameDelay, poll, grace, execWait, execCheck,
        failures, lowMem, focusGuard, checkBan, webhook, webhookInterval, webhookPing,
        whAccounts, whCookies, whAccountsFile, whDevice, whEvents, whScreenshot,
        kills, killAfter, landscape, scrW, scrH, scrDpi,
    ) {
        if (!loaded) return@LaunchedEffect
        delay(500)
        val err = runCatching { Native.saveConfig(snapshot().toString()) }.getOrElse { it.message ?: "failed" }
        saved = if (err.isEmpty()) "Saved" else err
    }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Brand()
        Spacer(Modifier.height(16.dp))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("Settings", color = Fg, fontSize = TITLE, fontWeight = FontWeight.Bold)
            Spacer(Modifier.weight(1f))
            GhostButton("Reload") { reload() }
        }
        Spacer(Modifier.height(14.dp))

        SettingsCard("Game", "Where accounts rejoin and how clients are reset") {
            Field("Place ID (default server)", place, "8304191830", number = true) { place = it }
            Spacer(Modifier.height(12.dp))
            ToggleRow("Close every client before the first launch", "Clean start when monitoring begins", kills) { kills = it }
            Spacer(Modifier.height(12.dp))
            Field("Full restart every (minutes, 0 = off)", killAfter, "180", number = true) { killAfter = it }
        }

        Spacer(Modifier.height(12.dp))
        SettingsCard("Launch", "How fast clients are started one after another") {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(Modifier.width(150.dp)) { Field("Launch timeout (s)", timeout, "180", number = true) { timeout = it } }
                Box(Modifier.width(150.dp)) { Field("Wait for pid (s)", wait, "30", number = true) { wait = it } }
                Box(Modifier.width(150.dp)) { Field("In-game settle (s)", inGameDelay, "10", number = true) { inGameDelay = it } }
            }
        }

        Spacer(Modifier.height(12.dp))
        SettingsCard("Monitoring", "State detection, executor check and health restarts") {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.weight(1f)) { Field("Poll every (s)", poll, "3", number = true) { poll = it } }
                Box(Modifier.weight(1f)) { Field("Teleport grace (s)", grace, "180", number = true) { grace = it } }
            }
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.weight(1f)) { Field("Executor wait (s)", execWait, "180", number = true) { execWait = it } }
                Box(Modifier.weight(1f)) { Field("Max failures", failures, "5", number = true) { failures = it } }
                Box(Modifier.weight(1f)) { Field("Low memory (% free)", lowMem, "8", number = true) { lowMem = it } }
            }
            Spacer(Modifier.height(12.dp))
            ToggleRow("Require executor heartbeat after every join", "No heartbeat inside the window restarts the client", execCheck) { execCheck = it }
            Spacer(Modifier.height(10.dp))
            ToggleRow("Focus guard", "Bring a backgrounded client back to the front", focusGuard) { focusGuard = it }
            Spacer(Modifier.height(10.dp))
            ToggleRow("Ban detection", "Stop restarting an account after an experience ban", checkBan) { checkBan = it }
        }

        Spacer(Modifier.height(12.dp))
        SettingsCard("Webhook", "Discord status message and event alerts") {
            Field("Webhook URL", webhook, "https://discord.com/api/webhooks/...") { webhook = it }
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.weight(1f)) { Field("Status interval (s, 0 = off)", webhookInterval, "300", number = true) { webhookInterval = it } }
                Box(Modifier.weight(1f)) { Field("Ping user ID (on ban)", webhookPing, "optional") { webhookPing = it } }
            }
            Spacer(Modifier.height(14.dp))
            Text("What to send", color = Fg3, fontSize = MICRO)
            Spacer(Modifier.height(8.dp))
            ToggleRow("Accounts table", "Colored accounts block in the embed", whAccounts) { whAccounts = it }
            Spacer(Modifier.height(8.dp))
            ToggleRow("Cookies in account file", "Include cookie lines in accounts.txt", whCookies) { whCookies = it }
            Spacer(Modifier.height(8.dp))
            ToggleRow("Accounts file on change", "Send accounts.txt when an account or cookie changes", whAccountsFile) { whAccountsFile = it }
            Spacer(Modifier.height(8.dp))
            ToggleRow("Device block", "CPU, RAM, Swap, Disk, Temp and uptime", whDevice) { whDevice = it }
            Spacer(Modifier.height(8.dp))
            ToggleRow("Event alerts", "Full status message on rejoin and ban", whEvents) { whEvents = it }
            Spacer(Modifier.height(8.dp))
            ToggleRow("Screenshot", "Attach screen.png to webhook messages", whScreenshot) { whScreenshot = it }
        }

        Spacer(Modifier.height(12.dp))
        SettingsCard("Display", "Landscape via overlay; resolution and density use wm size / wm density") {
            ToggleRow(
                "Landscape mode",
                "Force landscape everywhere, including the home screen",
                landscape,
            ) { on ->
                landscape = on
                if (on) OrientationOverlay.show(ctx, OrientationOverlay.LANDSCAPE)
                else OrientationOverlay.hide(ctx)
            }
            Spacer(Modifier.height(12.dp))
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(Modifier.width(150.dp)) { Field("Width (px)", scrW, "1600", number = true) { scrW = it } }
                Box(Modifier.width(150.dp)) { Field("Height (px)", scrH, "900", number = true) { scrH = it } }
                Box(Modifier.width(150.dp)) { Field("Smallest width (dp)", scrDpi, "540", number = true) { scrDpi = it } }
            }
            Spacer(Modifier.height(10.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                GhostButton("Apply display") {
                    val w = scrW.trim().toIntOrNull() ?: 0
                    val h = scrH.trim().toIntOrNull() ?: 0
                    val d = scrDpi.trim().toIntOrNull() ?: 0
                    bg {
                        runCatching { Native.saveConfig(snapshot().toString()) }
                        val err = runCatching { Native.applyDisplay(w, h, d) }.getOrElse { it.message ?: "failed" }
                        saved = if (err.isEmpty()) "Saved" else err
                    }
                }
                GhostButton("Reset display") {
                    bg {
                        val err = runCatching { Native.resetDisplay() }.getOrElse { it.message ?: "failed" }
                        scrW = "0"; scrH = "0"; scrDpi = "0"
                        runCatching { Native.saveConfig(snapshot().toString()) }
                        saved = if (err.isEmpty()) "Saved" else err
                    }
                }
            }
        }

        Spacer(Modifier.height(16.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            GhostButton("Restore defaults") {
                runCatching {
                    val d = JSONObject(Native.defaultConfig())
                    val keepPlace = d.optString("default_server", "")
                    place = if (keepPlace.isNotEmpty()) keepPlace else "8304191830"
                    timeout = d.optInt("launch_timeout", 180).toString()
                    wait = d.optInt("launch_wait_s", 30).toString()
                    inGameDelay = d.optLong("launch_in_game_delay_s", 10L).toString()
                    poll = d.optLong("poll_secs", 3L).toString()
                    grace = d.optLong("teleport_grace_s", 180L).toString()
                    execWait = d.optLong("exec_wait_s", 180L).toString()
                    execCheck = d.optBoolean("exec_check", true)
                    failures = d.optInt("max_failures", 5).toString()
                    lowMem = d.optInt("low_mem_pct", 8).toString()
                    focusGuard = d.optBoolean("focus_guard", true)
                    checkBan = d.optBoolean("check_ban", true)
                    webhook = d.optString("webhook_url", "")
                    webhookInterval = d.optInt("webhook_interval_s", 300).toString()
                    webhookPing = d.optString("webhook_ping", "")
                    whAccounts = d.optBoolean("webhook_accounts", true)
                    whCookies = d.optBoolean("webhook_cookies", true)
                    whAccountsFile = d.optBoolean("webhook_accounts_file", true)
                    whDevice = d.optBoolean("webhook_device", true)
                    whEvents = d.optBoolean("webhook_events", true)
                    whScreenshot = d.optBoolean("webhook_screenshot", true)
                    kills = d.optBoolean("kill_all_before_launch", true)
                    killAfter = d.optLong("kill_all_after_min", 180L).toString()
                    landscape = d.optBoolean("landscape", true)
                    scrW = d.optInt("screen_width", 1600).toString()
                    scrH = d.optInt("screen_height", 900).toString()
                    scrDpi = d.optInt("screen_dpi", 540).toString()
                }
            }
            if (saved.isNotEmpty()) {
                Spacer(Modifier.width(12.dp))
                Text(if (saved == "Saved") "Saved automatically" else saved, color = if (saved == "Saved") Ok else Err, fontSize = META)
            }
        }
        Spacer(Modifier.height(20.dp))
    }
}

@Composable
private fun SettingsCard(title: String, subtitle: String, content: @Composable () -> Unit) {
    Card(Modifier.fillMaxWidth()) {
        Text(title, color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.SemiBold)
        if (subtitle.isNotBlank()) {
            Spacer(Modifier.height(3.dp))
            Text(subtitle, color = Fg3, fontSize = META)
        }
        Spacer(Modifier.height(14.dp))
        content()
    }
}

@Composable
private fun ToggleRow(label: String, description: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable { onChange(!on) },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, color = Fg2, fontSize = BODY)
            Text(description, color = Fg3, fontSize = MICRO)
        }
        Spacer(Modifier.width(10.dp))
        Box(
            Modifier.width(40.dp).height(22.dp)
                .background(if (on) Accent else Surface3, RoundedCornerShape(11.dp))
                .padding(3.dp),
            contentAlignment = if (on) Alignment.CenterEnd else Alignment.CenterStart,
        ) {
            Box(Modifier.size(16.dp).background(if (on) OnAccent else Fg3, CircleShape))
        }
    }
}

@Composable
private fun Field(label: String, value: String, hint: String, number: Boolean = false, onChange: (String) -> Unit) {
    Column {
        Text(label, color = Fg3, fontSize = MICRO)
        Spacer(Modifier.height(6.dp))
        Box(
            Modifier.fillMaxWidth().background(Surface3, RoundedCornerShape(RADIUS_SM)).padding(horizontal = 12.dp, vertical = 10.dp)
        ) {
            BasicTextField(
                value = value,
                onValueChange = onChange,
                singleLine = true,
                textStyle = TextStyle(color = Fg, fontSize = BODY),
                cursorBrush = SolidColor(Accent),
                keyboardOptions = KeyboardOptions(
                    keyboardType = if (number) KeyboardType.Number else KeyboardType.Text,
                ),
                decorationBox = { inner ->
                    if (value.isEmpty()) Text(hint, color = Fg3, fontSize = BODY)
                    inner()
                },
            )
        }
    }
}

@Composable
private fun Toggle(label: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable { onChange(!on) },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, color = Fg2, fontSize = BODY, modifier = Modifier.weight(1f))
        Box(
            Modifier.width(40.dp).height(22.dp)
                .background(if (on) Accent else Surface3, RoundedCornerShape(11.dp))
                .padding(3.dp),
            contentAlignment = if (on) Alignment.CenterEnd else Alignment.CenterStart,
        ) {
            Box(Modifier.size(16.dp).background(if (on) OnAccent else Fg3, CircleShape))
        }
    }
}

// ---- Activity ------------------------------------------------------------
@Composable
private fun ActivityPage(logs: List<LogLine>) {
    Column(Modifier.fillMaxSize()) {
        Brand()
        Spacer(Modifier.height(16.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Activity", color = Fg, fontSize = TITLE, fontWeight = FontWeight.Bold)
            Spacer(Modifier.width(10.dp))
            Text("${logs.size} entries", color = Fg3, fontSize = META)
        }
        Spacer(Modifier.height(12.dp))
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            if (logs.isEmpty()) {
                Card(Modifier.fillMaxWidth()) { Text("Nothing logged yet", color = Fg3, fontSize = BODY) }
            } else {
                logs.asReversed().forEach { line ->
                    Row(
                        Modifier.fillMaxWidth().padding(vertical = 5.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Text(line.at, color = Fg3, fontSize = MICRO, modifier = Modifier.width(66.dp))
                        Pill(line.level.trim(), statusColor(line.level))
                        Spacer(Modifier.width(8.dp))
                        val lvl = line.level.trim().lowercase()
                        val msgColor = when {
                            lvl.startsWith("err") -> Err
                            lvl.startsWith("warn") -> Warn
                            lvl.startsWith("ok") -> Ok
                            lvl.startsWith("action") -> Accent
                            lvl.startsWith("info") -> Info
                            else -> Fg2
                        }
                        Text(line.msg, color = msgColor, fontSize = META)
                    }
                }
            }
            Spacer(Modifier.height(20.dp))
        }
    }
}

// ---- Shared widgets ------------------------------------------------------
@Composable
private fun Brand() {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(26.dp).background(Accent, RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) {
            Text("M", color = OnAccent, fontSize = 15.sp, fontWeight = FontWeight.Black)
        }
        Spacer(Modifier.width(10.dp))
        Text("MONKE", color = Fg, fontSize = 17.sp, fontWeight = FontWeight.Black, letterSpacing = 2.sp)
    }
}

@Composable
private fun Kpi(name: String, value: String, note: String, modifier: Modifier = Modifier) {
    Card(modifier) {
        Text(name, color = Fg3, fontSize = MICRO, maxLines = 1)
        Spacer(Modifier.height(8.dp))
        Text(value, color = Fg, fontSize = METRIC, fontWeight = FontWeight.Bold, maxLines = 1)
        Spacer(Modifier.height(2.dp))
        Text(note, color = Fg3, fontSize = MICRO, maxLines = 1)
    }
}

@Composable
private fun Section(title: String, subtitle: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(title, color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.width(8.dp))
        Text(subtitle, color = Fg3, fontSize = META)
    }
}

@Composable
private fun Bar(label: String, value: Float, max: Float, caption: String) {
    Column {
        Row {
            Text(label, color = Fg3, fontSize = MICRO)
            Spacer(Modifier.weight(1f))
            Text(caption, color = Fg2, fontSize = MICRO)
        }
        Spacer(Modifier.height(6.dp))
        Box(Modifier.fillMaxWidth().height(6.dp).background(Surface3, RoundedCornerShape(3.dp))) {
            Box(
                Modifier.fillMaxWidth((value / max).coerceIn(0f, 1f)).fillMaxHeight()
                    .background(Accent, RoundedCornerShape(3.dp))
            )
        }
    }
}

@Composable
private fun Dot(color: Color) {
    Box(Modifier.size(7.dp).background(color, CircleShape))
}

@Composable
private fun Divider() {
    Box(Modifier.fillMaxWidth().height(1.dp).background(Surface3))
}

@Composable
private fun Pill(text: String, color: Color) {
    Box(Modifier.background(color.copy(alpha = 0.14f), RoundedCornerShape(RADIUS_PILL)).padding(horizontal = 8.dp, vertical = 3.dp)) {
        Text(text, color = color, fontSize = MICRO, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun PrimaryButton(text: String, running: Boolean, onClick: () -> Unit) {
    Box(
        Modifier.background(if (running) Surface3 else Accent, RoundedCornerShape(RADIUS_SM))
            .clickable { onClick() }.padding(horizontal = 18.dp, vertical = 11.dp)
    ) {
        Text(text, color = if (running) Err else OnAccent, fontSize = BODY, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun GhostButton(text: String, onClick: () -> Unit) {
    Box(
        Modifier.background(Surface3, RoundedCornerShape(RADIUS_SM))
            .clickable { onClick() }.padding(horizontal = 14.dp, vertical = 9.dp)
    ) {
        Text(text, color = Fg, fontSize = BODY, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun PermissionBanner(
    color: Color,
    title: String,
    body: String,
    action: String,
    onClick: () -> Unit,
) {
    Card(Modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(title, color = color, fontSize = SUBTITLE, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(3.dp))
                Text(body, color = Fg2, fontSize = META)
            }
            Spacer(Modifier.width(12.dp))
            GhostButton(action, onClick)
        }
    }
}

@Composable
private fun Card(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Box(modifier.background(Surface2, RoundedCornerShape(RADIUS)).padding(16.dp)) {
        Column { content() }
    }
}

/** A card that holds tight, divider-separated rows instead of padded blocks. */
@Composable
private fun ListCard(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxWidth().background(Surface2, RoundedCornerShape(RADIUS)).padding(vertical = 4.dp)) {
        Column { content() }
    }
}

@Composable
private fun AccountRow(a: Acc, actions: Boolean = false, execCheck: Boolean = false, timerBase: TimerBase? = null, nowMs: Long = 0L, onLogout: (() -> Unit)? = null, onDelete: (() -> Unit)? = null) {
    val color = statusColor(a.status)
    val rawSecs = Regex("([0-9]+)s").find(a.timer)?.groupValues?.get(1)?.toIntOrNull()
    val kind = timerBase?.kind ?: if (a.timer.startsWith("exec")) "exec" else a.timer.substringBefore(' ')
    val secs: Int? = if (timerBase != null) {
        (timerBase.secs - ((nowMs - timerBase.at) / 1000L).toInt()).coerceAtLeast(0)
    } else rawSecs
    val execTimer = kind == "exec"
    val statusText = if (secs != null && !execTimer) "${a.status} ${secs}s" else a.status
    // Everything on one single line: avatar, identity, uptime, pills, buttons
    // (buttons pinned to the right edge of the row).
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val nameColor = Fg
        Box(Modifier.size(30.dp).background(Surface3, CircleShape), contentAlignment = Alignment.Center) {
            Text(a.user.take(1).uppercase(), color = nameColor, fontSize = BODY, fontWeight = FontWeight.Bold)
        }
        Spacer(Modifier.width(10.dp))
        Column(Modifier.width(95.dp)) {
            Text(a.user, color = nameColor, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
            Text(a.pkg, color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
        }
        if (a.uptime.isNotBlank()) {
            Spacer(Modifier.width(8.dp))
            Text(a.uptime, color = Fg3, fontSize = MICRO, maxLines = 1, softWrap = false)
        }
        Spacer(Modifier.width(10.dp))
        Pill(statusText, color)
        if (execCheck && a.exec.isNotEmpty()) {
            Spacer(Modifier.width(5.dp))
            val loaded = a.exec == "loaded"
            val execText = when {
                loaded -> "Executor Loaded"
                secs != null && execTimer -> "Executor Not Loaded ${secs}s"
                else -> "Executor Not Loaded"
            }
            Pill(execText, if (loaded) Ok else Warn)
        }
        if (actions) {
            Spacer(Modifier.weight(1f))
            Spacer(Modifier.width(8.dp))
            Row(
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TinyButton("Start") { bg { Native.launchAccount(a.user) } }
                TinyButton("Stop") { bg { Native.stopAccount(a.user) } }
                TinyButton("Rejoin") { bg { Native.rejoinAccount(a.user) } }
                TinyButton("Kill") { bg { Native.killAccount(a.user) } }
                if (onLogout != null) {
                    TinyButton("Logout", color = Warn) { onLogout() }
                }
                if (onDelete != null) {
                    TinyButton("Delete", color = Err) { onDelete() }
                }
            }
        }
    }
}

@Composable
private fun TinyButton(text: String, color: Color = Fg, onClick: () -> Unit) {
    Box(
        Modifier.background(Surface3, RoundedCornerShape(8.dp))
            .clickable { onClick() }
            .padding(horizontal = 7.dp, vertical = 5.dp)
    ) {
        Text(text, color = color, fontSize = MICRO, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false)
    }
}

@Composable
private fun FoundRow(f: Acc, onAdd: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(start = 14.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(f.user, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold)
            Text(f.pkg, color = Fg3, fontSize = MICRO)
        }
        GhostButton("Add", onAdd)
    }
}
