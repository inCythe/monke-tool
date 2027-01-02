package com.monke.tool

import android.content.ContentProviderClient
import android.content.Context
import android.net.Uri
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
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
    fun front(value: Boolean) { foreground = value; if (value) restoreSelected(); wake.trySend(Unit) }
    fun opened(pkg: String?) { selected = pkg; restoreSelected(); wake.trySend(Unit) }

    @Synchronized fun start(ctx: Context) {
        if (!BuildConfig.RENDER_ADAPTER_PROTOTYPE || started) return
        started = true
        val app = ctx.applicationContext
        prefs = app.getSharedPreferences(MonkeService.PREFS, Context.MODE_PRIVATE)
        enabled = prefs!!.getBoolean("native_headless", true); on = enabled
        scope.launch {
            val clients = handles
            val samples = HashMap<String, VisualSample>()
            val retry = HashMap<String, Long>()
            while (isActive) {
                val monitored = if (on && Native.load()) runCatching { Native.renderAdapterTargets() }.getOrDefault("")
                    .lineSequence().mapNotNull { it.split('\t').takeIf { p -> p.size == 2 }?.first() }.toSet() else emptySet()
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
                    if (background && now < (retry[pkg] ?: 0)) {
                        fresh[pkg] = HeadlessReport(HeadlessPhase.Unavailable, "Headless reconnecting", at = now)
                        continue
                    }
                    val result = runCatching {
                        val began = SystemClock.elapsedRealtime()
                        val client = clients[pkg] ?: app.contentResolver.acquireUnstableContentProviderClient(Uri.parse("content://$pkg.monke.render"))
                            ?.also { clients[pkg] = it } ?: error("Adapter not available")
                        var suppress = background
                        val answer = synchronized(client) {
                            suppress = background && !(foreground && selected == pkg)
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
                        reducedNow[pkg] = suppressed
                        Screens.thumbnails(pkg, !suppressed)
                        val report = if (api == 2) {
                            check(status.optString("kind") == "visual-jobs")
                            val sample = VisualSample(pid, status.getLong("sampleUptimeMs"), status.getLong("prepareCalls"), status.getLong("drawCalls"), status.getLong("skippedPrepare"), status.getLong("skippedDraw"))
                            // Adapter timestamps are relative to its own load time.
                            // Freshness uses RPC duration; counter deltas use that relative clock.
                            check(SystemClock.elapsedRealtime() - began <= 3000)
                            visualReport(samples.put(pkg, sample), sample, suppress, suppressed, status.optBoolean("attached"), status.optBoolean("unsupported"), status.optInt("errorCode"))
                        } else {
                            HeadlessReport(if (suppress) HeadlessPhase.Waiting else HeadlessPhase.Normal,
                                if (suppress) "Legacy drawing reduction" else "Drawing restored", "Visual-job adapter required for confirmed headless")
                        }
                        report.copy(at = SystemClock.elapsedRealtime())
                    }
                    result.onSuccess { fresh[pkg] = it; retry.remove(pkg) }.onFailure {
                        fresh[pkg] = HeadlessReport(HeadlessPhase.Unavailable, "Headless unavailable", "Could not confirm adapter status", now)
                        reducedNow[pkg] = false
                        Screens.thumbnails(pkg, true)
                        runCatching { clients.remove(pkg)?.close() }
                        samples.remove(pkg)
                        retry[pkg] = now + 4000
                    }
                }
                samples.keys.retainAll(targets.keys); retry.keys.retainAll(targets.keys)
                withContext(Dispatchers.Main) {
                    reports.keys.retainAll(fresh.keys); reports.putAll(fresh)
                    reduced.keys.retainAll(reducedNow.keys); reduced.putAll(reducedNow)
                }
                if (on) withTimeoutOrNull(2000) { wake.receive() } else wake.receive()
            }
        }
    }
}
