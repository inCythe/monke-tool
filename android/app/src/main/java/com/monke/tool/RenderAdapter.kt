package com.monke.tool

import android.content.ContentProviderClient
import android.content.Context
import android.net.Uri
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.util.Locale

private data class VisualSample(val pid: Int, val at: Long, val cpu: Long, val prepare: Long, val skipped: Long)

/** Renewable background leases for compatible, already-running clients. */
internal object RenderAdapter {
    var enabled by mutableStateOf(false)
        private set
    val words = mutableStateMapOf<String, String>()
    val reduced = mutableStateMapOf<String, Boolean>()
    @Volatile private var selected: String? = null
    @Volatile private var foreground = false
    @Volatile private var on = false
    private var started = false
    private var prefs: android.content.SharedPreferences? = null
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    fun enable(value: Boolean) {
        if (!BuildConfig.RENDER_ADAPTER_PROTOTYPE) return
        enabled = value
        on = value
        prefs?.edit()?.putBoolean("native_headless", value)?.apply()
        wake.trySend(Unit)
    }
    fun front(value: Boolean) { foreground = value; wake.trySend(Unit) }
    fun opened(pkg: String?) { selected = pkg; wake.trySend(Unit) }

    @Synchronized fun start(ctx: Context) {
        if (!BuildConfig.RENDER_ADAPTER_PROTOTYPE || started) return
        started = true
        val app = ctx.applicationContext
        prefs = app.getSharedPreferences(MonkeService.PREFS, Context.MODE_PRIVATE)
        enabled = prefs!!.getBoolean("native_headless", true)
        on = enabled
        scope.launch {
            val clients = HashMap<String, ContentProviderClient>()
            val retry = HashMap<String, Long>()

            val samples = HashMap<String, VisualSample>()
            while (true) {
                val targets = if (on && Native.load()) runCatching { Native.renderAdapterTargets() }.getOrDefault("")
                    .lineSequence().mapNotNull { line ->
                        val p = line.split('\t')
                        if (p.size == 2 && p[0].matches(Regex("[A-Za-z0-9_.]+"))) p[0] to (p[1] == "1") else null
                    }.toMap().toMutableMap() else mutableMapOf<String, Boolean>()
                val active = selected?.takeIf { foreground }
                if (on && active != null) targets[active] = false
                val fresh = HashMap<String, String>()
                val reducedNow = HashMap<String, Boolean>()
                // Restore through existing handles, then close. This does not
                // auto-start a client that monitoring has already stopped.
                for (pkg in clients.keys.toList()) if (pkg !in targets) {
                    runCatching { clients[pkg]?.call("mode", "normal", null) }
                    runCatching { clients.remove(pkg)?.close() }
                }
                for ((pkg, background) in targets) {
                    val now = SystemClock.elapsedRealtime()
                    // Resolve without acquiring: an ordinary client must not be
                    // started just to discover it has no adapter.
                    if (app.packageManager.resolveContentProvider("$pkg.monke.render", 0) == null) continue
                    val suppress = background
                    if (now < (retry[pkg] ?: 0L)) { fresh[pkg] = "Native adapter unavailable"; continue }
                    val result = runCatching {
                        val client = clients[pkg] ?: app.contentResolver.acquireUnstableContentProviderClient(Uri.parse("content://$pkg.monke.render"))
                            ?.also { clients[pkg] = it } ?: error("Adapter not installed")
                        val answer = client.call("mode", if (suppress) "background" else "normal", null)
                        if (answer?.getBoolean("available") != true) error("Adapter unavailable")
                        val status = JSONObject(answer.getString("status") ?: error("No adapter status"))
                        val api = status.optInt("api")
                        if (api != 1 && api != 2) error("Unsupported adapter")
                        reducedNow[pkg] = status.optBoolean("reduced")
                        if (api == 2) {
                            if (status.optString("kind") != "visual-jobs") error("Unsupported adapter")
                            val sample = VisualSample(status.optInt("pid"), status.optLong("sampleUptimeMs"), status.optLong("processCpuMs"), status.optLong("prepareCalls"), status.optLong("skippedPrepare"))
                            val before = samples.put(pkg, sample)
                            val valid = before != null && before.pid == sample.pid && sample.at > before.at && sample.cpu >= before.cpu && sample.prepare >= before.prepare && sample.skipped >= before.skipped
                            val metrics = if (valid && before != null) {
                                val elapsed = (sample.at - before.at).toDouble()
                                String.format(Locale.ROOT, "%.0f prep/s · %.0f skip/s", (sample.prepare - before.prepare) * 1000.0 / elapsed, (sample.skipped - before.skipped) * 1000.0 / elapsed)
                            } else "Measuring visual jobs…"
                            val label = when {
                                status.optBoolean("unsupported") -> "Drawing normal · adapter error ${status.optInt("errorCode")}"
                                !status.optBoolean("attached") -> "Drawing normal · waiting for engine"
                                status.optBoolean("reduced") && valid && before != null && sample.skipped > before.skipped -> "Visual jobs skipped · prototype"
                                status.optBoolean("reduced") -> "Visual skip requested · no new skips"
                                !background -> "Drawing normal · visual prototype"
                                else -> "Drawing normal · warming up"
                            }
                            "$label\n$metrics"
                        } else when {
                            status.optBoolean("unsupported") -> "Drawing normal · unsupported path"
                            status.optBoolean("reduced") && status.optLong("skipped") > 0 -> "GLES draws reduced · prototype"
                            status.optBoolean("reduced") -> "GLES reduction requested"
                            !background -> "Drawing normal · prototype"
                            status.optLong("glesSwaps") == 0L -> "Drawing normal · waiting for GLES"
                            else -> "Drawing normal · warming up"
                        }
                    }
                    result.onSuccess { fresh[pkg] = it; retry.remove(pkg) }.onFailure {
                        fresh[pkg] = "Native adapter unavailable"
                        runCatching { clients.remove(pkg)?.close() }
                        retry[pkg] = now + 30_000
                    }
                }
                retry.keys.retainAll(targets.keys)
                samples.keys.retainAll(targets.keys)
                withContext(Dispatchers.Main) {
                    words.keys.retainAll(fresh.keys)
                    words.putAll(fresh)
                    reduced.keys.retainAll(reducedNow.keys)
                    reduced.putAll(reducedNow)
                }
                if (on) withTimeoutOrNull(2_000) { wake.receive() } else wake.receive()
            }
        }
    }
}
