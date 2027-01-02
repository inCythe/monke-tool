package com.monke.tool

import android.content.ContentProviderClient
import android.content.Context
import android.net.Uri
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import org.json.JSONObject

/** Leased visual-job control for running clients, independently of monitoring. */
internal object RenderAdapter {
    var enabled by mutableStateOf(false)
        private set
    val reports = mutableStateMapOf<String, HeadlessReport>()
    val reduced = mutableStateMapOf<String, Boolean>()
    var compatibility by mutableStateOf(false)
        private set
    @Volatile private var compatible = false
    var warmupSeconds by mutableIntStateOf(10)
        private set
    @Volatile private var warmupDelayMs = 10_000L
    @Volatile private var selected: String? = null
    @Volatile private var foreground = false
    @Volatile private var on = false
    private var started = false
    private var prefs: android.content.SharedPreferences? = null
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val handles = java.util.concurrent.ConcurrentHashMap<String, ContentProviderClient>()

    private fun restoreSelected() {
        val pkg = selected?.takeIf { foreground } ?: return
        scope.launch { runCatching { handles[pkg]?.let { synchronized(it) { it.call("mode", "normal", null) } } } }
    }

    fun enable(value: Boolean) {
        enabled = value; on = value
        prefs?.edit()?.putBoolean("native_headless", value)?.apply()
        wake.trySend(Unit)
    }
    fun compatibility(value: Boolean) {
        compatibility = value; compatible = value
        prefs?.edit()?.putBoolean("native_headless_compat", value)?.apply()
        wake.trySend(Unit)
    }
    fun configureWarmup(seconds: Int) {
        warmupSeconds = seconds.coerceIn(0, 300)
        warmupDelayMs = warmupSeconds * 1000L
        prefs?.edit()?.putInt("native_headless_warmup_seconds", warmupSeconds)?.apply()
        wake.trySend(Unit)
    }
    fun front(value: Boolean) { foreground = value; if (value) restoreSelected(); wake.trySend(Unit) }
    fun opened(pkg: String?) { selected = pkg; restoreSelected(); wake.trySend(Unit) }

    @Synchronized fun start(ctx: Context) {
        if (!BuildConfig.RENDER_ADAPTER_PROTOTYPE || started) return
        started = true
        val app = ctx.applicationContext
        prefs = app.getSharedPreferences(MonkeService.PREFS, Context.MODE_PRIVATE)
        enabled = prefs!!.getBoolean("native_headless", true); on = enabled
        compatibility = prefs!!.getBoolean("native_headless_compat", false); compatible = compatibility
        configureWarmup(prefs!!.getInt("native_headless_warmup_seconds", 10))
        scope.launch {
            val clients = handles
            val samples = HashMap<String, VisualSample>()
            val retry = HashMap<String, Long>()
            val warmup = HashMap<String, HeadlessWarmup>()
            val warmed = HashMap<String, Int>()
            var priorCompatibility = compatible
            while (isActive) {
                if (priorCompatibility != compatible) { warmup.clear(); priorCompatibility = compatible }
                val verdicts = if (on && Native.load()) runCatching { Native.renderAdapterTargets() }.getOrDefault("")
                    .lineSequence().map { it.split('\t') }.filter { it.size >= 2 && it[0].isNotEmpty() }.toList() else emptyList()
                val monitored = verdicts.map { it[0] }.toSet()
                val inGame = verdicts.filter { it.getOrNull(2) == "1" }.map { it[0] }.toSet()
                var live = if (on) Screens.runningClients() else emptyMap()
                val adapted = if (on) Screens.all.keys.filter { pkg ->
                    app.packageManager.resolveContentProvider("$pkg.monke.render", 0)?.packageName == pkg
                } else emptyList()
                // Some phones deny the system helper's inventory. The already
                // authenticated native stats broker is a read-only fallback.
                if (on && adapted.isNotEmpty() && live.isNullOrEmpty()) {
                    val rows = ProcBroker.sample(app, adapted, updateBaseline = false)
                    if (rows != null) {
                        val found = HashMap<String, Set<Int>>()
                        for (i in 0 until rows.length()) {
                            val row = rows.getJSONObject(i)
                            if (!row.optBoolean("available")) continue
                            val pids = row.optJSONArray("pids") ?: continue
                            val ids = (0 until pids.length()).map { pids.getInt(it) }.filter { it > 0 }.toSet()
                            if (ids.isNotEmpty()) found[row.getString("package")] = ids
                        }
                        live = live.orEmpty() + found
                    }
                }
                val active = selected?.takeIf { foreground }
                val targets = if (on) headlessTargets(live?.keys, monitored, active) else emptyMap()
                val fresh = HashMap<String, HeadlessReport>()
                val reducedNow = HashMap<String, Boolean>()
                for (pkg in clients.keys.toList()) if (pkg !in targets) {
                    runCatching { clients[pkg]?.call("mode", "normal", null) }
                    runCatching { clients.remove(pkg)?.close() }
                    Screens.thumbnails(pkg, true)
                }
                for ((pkg, background) in targets) {
                    val now = SystemClock.elapsedRealtime()
                    val provider = app.packageManager.resolveContentProvider("$pkg.monke.render", 0)
                    if (provider?.packageName != pkg || provider.name != "astral.render.RenderControl") {
                        fresh[pkg] = HeadlessReport(HeadlessPhase.Missing, "Headless unavailable", "Adapter not installed", now)
                        Screens.thumbnails(pkg, true)
                        continue
                    }
                    val warmedPid = warmed[pkg]
                    val sameWarmedProcess = warmedPid != null && live?.get(pkg)?.contains(warmedPid) == true
                    if (!background) {
                        warmup.remove(pkg)
                    } else if (pkg !in inGame && !sameWarmedProcess) {
                        warmup.remove(pkg)
                        warmed.remove(pkg)
                    }
                    if (compatible && background && pkg !in inGame && !sameWarmedProcess) {
                        // Match the known-working prototype: don't install hooks
                        // during startup just to discover the renderer isn't ready.
                        // Keep already-warmed processes headless across teleports.
                        runCatching { clients[pkg]?.let { synchronized(it) { it.call("mode", "normal", null) } } }
                        Screens.thumbnails(pkg, true)
                        fresh[pkg] = HeadlessReport(HeadlessPhase.Starting, "Waiting for stable game", "Needs a fresh in-game monitor state", now)
                        reducedNow[pkg] = false
                        continue
                    }
                    if (background && now < (retry[pkg] ?: 0)) {
                        fresh[pkg] = HeadlessReport(HeadlessPhase.Unavailable, "Headless reconnecting", at = now)
                        continue
                    }
                    val result = runCatching {
                        val began = SystemClock.elapsedRealtime()
                        val newHandle = !clients.containsKey(pkg)
                        val client = clients[pkg] ?: app.contentResolver.acquireUnstableContentProviderClient(Uri.parse("content://$pkg.monke.render"))
                            ?.also { clients[pkg] = it } ?: error("Adapter not available")
                        var suppress = background
                        val answer = synchronized(client) {
                            suppress = background && !(foreground && selected == pkg)
                            if (compatible && !sameWarmedProcess) suppress = suppress && !newHandle && compatibleHeadlessReady(warmup[pkg], samples[pkg], SystemClock.elapsedRealtime(), warmupDelayMs)
                            client.call("mode", if (suppress) "background" else "normal", null)
                        }
                        check(answer?.getBoolean("available") == true)
                        val status = JSONObject(answer.getString("status") ?: error("No adapter status"))
                        val api = status.getInt("api")
                        check(api == 1 || api == 2)
                        val pid = status.optInt("pid")
                        val expected = live?.get(pkg)
                        check(api == 1 || expected.isNullOrEmpty() || pid in expected) { "Client restarted" }
                        val suppressed = suppress && status.optBoolean("reduced") && !status.optBoolean("unsupported")
                        if (suppressed && pid > 0) warmed[pkg] = pid
                        reducedNow[pkg] = suppressed
                        Screens.thumbnails(pkg, !suppressed)
                        var report = if (api == 2) {
                            check(status.optString("kind") == "visual-jobs")
                            val sample = VisualSample(pid, status.getLong("sampleUptimeMs"), status.getLong("prepareCalls"), status.getLong("drawCalls"), status.getLong("skippedPrepare"), status.getLong("skippedDraw"))
                            // Adapter timestamps are relative to its own load time.
                            // Freshness uses RPC duration; counter deltas use that relative clock.
                            check(SystemClock.elapsedRealtime() - began <= 3000)
                            val before = samples.put(pkg, sample)
                            if (compatible && background && !(foreground && selected == pkg) && status.optBoolean("attached") && warmup[pkg]?.pid != pid) warmup[pkg] = HeadlessWarmup(pid, SystemClock.elapsedRealtime())
                            visualReport(before, sample, suppress, suppressed, status.optBoolean("attached"), status.optBoolean("unsupported"), status.optInt("errorCode"))
                        } else {
                            HeadlessReport(if (suppress) HeadlessPhase.Waiting else HeadlessPhase.Normal,
                                if (suppress) "Legacy drawing reduction" else "Drawing restored", "Visual-job adapter required for confirmed headless")
                        }
                        if (compatible && background && !(foreground && selected == pkg) && report.phase == HeadlessPhase.Normal) {
                            val remaining = warmup[pkg]?.let { ((warmupDelayMs - (SystemClock.elapsedRealtime() - it.since)).coerceAtLeast(0) + 999) / 1000 } ?: warmupDelayMs / 1000
                            report = HeadlessReport(HeadlessPhase.Starting, "Headless warming up", "${remaining}s left")
                        }
                        report.copy(at = SystemClock.elapsedRealtime())
                    }
                    result.onSuccess { fresh[pkg] = it; retry.remove(pkg) }.onFailure {
                        fresh[pkg] = HeadlessReport(HeadlessPhase.Unavailable, "Headless unavailable", "Could not confirm adapter status", now)
                        reducedNow[pkg] = false
                        Screens.thumbnails(pkg, true)
                        runCatching { clients.remove(pkg)?.close() }
                        samples.remove(pkg)
                        warmup.remove(pkg)
                        warmed.remove(pkg)
                        retry[pkg] = now + 4000
                    }
                }
                samples.keys.retainAll(targets.keys); retry.keys.retainAll(targets.keys)
                warmup.keys.retainAll(targets.keys); warmed.keys.retainAll(targets.keys)
                withContext(Dispatchers.Main) {
                    reports.keys.retainAll(fresh.keys); reports.putAll(fresh)
                    reduced.keys.retainAll(reducedNow.keys); reduced.putAll(reducedNow)
                }
                if (on) withTimeoutOrNull(2000) { wake.receive() } else wake.receive()
            }
        }
    }
}
