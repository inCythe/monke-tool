package com.monke.tool

import android.os.Environment
import android.os.StatFs
import androidx.compose.runtime.mutableStateMapOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal data class ClientUsage(val processes: Int, val available: Boolean, val cores: Double?, val rssMiB: Long, val reason: String = "", val cpuPct: Double? = null, val ramPct: Double? = null)

/** One caller while UI is visible. Root helper batches every client's proc reads. */
internal object ClientResources {
    val clients = mutableStateMapOf<String, ClientUsage>()
    private var lastDisk = 0L
    private var disk = 0
    suspend fun refresh(ctx: android.content.Context, model: AppModel) {
        val packages = withContext(Dispatchers.Main) { model.clients.map { it.pkg } }
        val opened = withContext(Dispatchers.Main) { model.clients.filter { it.open }.map { it.pkg }.toSet() }
        val text = Screens.stats(if (ProcBroker.needed) emptyList() else packages) ?: run {
            withContext(Dispatchers.Main) {
                clients.keys.retainAll(packages.toSet())
                for (p in packages) clients[p] = ClientUsage(0, false, null, 0)
                model.live = model.live.copy(cpuPct = -1)
            }
            return
        }
        val json = runCatching { JSONObject(text) }.getOrNull() ?: return
        var items = json.optJSONArray("clients") ?: return
        if (packages.isNotEmpty() && (ProcBroker.needed || (0 until items.length()).any {
            val row = items.getJSONObject(it)
            !row.optBoolean("available") || (row.optString("package") in opened && row.optInt("processes") == 0)
        })) {
            ProcBroker.needed = true
            items = ProcBroker.sample(ctx, packages) ?: JSONArrayUnavailable(packages, ProcBroker.problem)
        }
        val values = HashMap<String, ClientUsage>()
        for (i in 0 until items.length()) {
            val row = items.optJSONObject(i) ?: continue
            val pkg = row.optString("package")
            if (pkg !in packages) continue
            if (pkg in opened && row.optInt("processes") == 0 && row.optBoolean("available")) {
                row.put("available", false).put("reason", "Client process not visible to stats helper")
            }
            values[pkg] = ClientUsage(row.optInt("processes"), row.optBoolean("available"),
                if (row.optBoolean("sampled")) row.optDouble("cores") else null,
                row.optLong("rssBytes") / (1024 * 1024), row.optString("reason"),
                resourceShare(if (row.optBoolean("sampled")) row.optDouble("cores") else null, json.optInt("cpuCount").toDouble()),
                resourceShare(row.optLong("rssBytes").toDouble(), json.optLong("memTotalKb") * 1024.0))
        }
        val at = json.optLong("at")
        if (at - lastDisk >= 10_000 || lastDisk == 0L) {
            disk = runCatching { StatFs(Environment.getDataDirectory().path).let { (100 - it.availableBytes * 100 / it.totalBytes).toInt() } }.getOrDefault(disk)
            lastDisk = at
        }
        val total = json.optLong("memTotalKb")
        val used = json.optLong("memUsedKb")
        withContext(Dispatchers.Main) {
            clients.keys.retainAll(values.keys); clients.putAll(values)
            if (total > 0) model.live = LiveTel((used / 1024).toInt(), (total / 1024).toInt(), (used * 1000 / total).toInt(), json.optInt("cpuPct", -1), disk)
        }
    }
    private fun JSONArrayUnavailable(packages: List<String>, reason: String) = org.json.JSONArray().apply {
        packages.forEach { put(JSONObject().put("package", it).put("available", false).put("reason", reason)) }
    }
}
