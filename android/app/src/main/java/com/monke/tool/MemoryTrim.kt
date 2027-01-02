package com.monke.tool

import android.content.Context
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.*
import org.json.JSONObject

/** Optional background reclaim. One client per turn; no restarting or global memory changes. */
internal object MemoryTrim {
    var status by mutableStateOf("Off")
        private set
    private var started = false
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val last = HashMap<String, Long>()
    private var turn = 0

    @Synchronized fun start(ctx: Context) {
        if (started) return
        started = true
        val app = ctx.applicationContext
        scope.launch {
            while (isActive) {
                var text = "Off"
                runCatching {
                    if (!Native.load()) return@runCatching
                    val cfg = JSONObject(Native.configJson())
                    if (!cfg.optBoolean("ram_trim")) return@runCatching
                    val accounts = readAccounts()
                    val all = clientsOf(accounts, readOthers()).filter { it.open }
                    if (all.isEmpty()) { text = "No open clients"; return@runCatching }
                    val smart = cfg.optBoolean("ram_trim_smart_pause", true)
                    val eligible = if (!smart) all else all.filter { c ->
                        val a = accounts.find { it.pkg == c.pkg }
                        val cap = cfg.optInt("client_fps_cap")
                        val threshold = if (cap > 0) (cap / 2).coerceIn(2, 10) else 10
                        // Fresh FPS is reset to zero by the engine when heartbeat data expires.
                        a == null || (a.status == "Online" && a.fps >= threshold)
                    }
                    if (eligible.isEmpty()) {
                        text = "Smart pause: game loading, low FPS, or FPS data unavailable"
                        return@runCatching
                    }
                    val level = cfg.optString("ram_trim_level", "gentle")
                    val interval = when (level) { "strong" -> 30_000L; "gentle" -> 90_000L; else -> 60_000L }
                    val now = SystemClock.elapsedRealtime()
                    last.keys.retainAll(all.map { it.pkg }.toSet())
                    val due = (eligible.indices).map { eligible[(it + turn) % eligible.size] }
                        .firstOrNull { now - (last[it.pkg] ?: -interval) >= interval }
                    if (due == null) {
                        // Keep the existing small broker alive; also refresh storage-pressure history.
                        if (ProcBroker.sample(app, emptyList(), memoryObserve = true, updateBaseline = false) == null) text = ProcBroker.problem
                        else text = status.takeUnless { it == "Off" || it == "No open clients" } ?: "Waiting for the next trimming turn"
                        return@runCatching
                    }
                    val uid = app.packageManager.getApplicationInfo(due.pkg, 0).uid
                    if (all.count { runCatching { app.packageManager.getApplicationInfo(it.pkg, 0).uid == uid }.getOrDefault(false) } != 1) {
                        text = "Shared client UID; trimming skipped"
                        return@runCatching
                    }
                    val request = JSONObject().put("level", level).put("limitMb", cfg.optInt("ram_trim_mb", 512))
                        .put("smartPause", smart)
                    last[due.pkg] = now; turn++
                    val result = ProcBroker.sample(app, listOf(due.pkg), request, memoryObserve = true, updateBaseline = false)
                    text = if (result == null) ProcBroker.problem else "${due.letter}: ${ProcBroker.trimStatus}"
                }.onFailure { text = "RAM trimming unavailable" }
                withContext(Dispatchers.Main) { status = text }
                delay(10_000)
            }
        }
    }
}
