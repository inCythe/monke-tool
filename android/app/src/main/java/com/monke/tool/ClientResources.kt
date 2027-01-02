package com.monke.tool

import android.os.Environment
import android.os.StatFs
import androidx.compose.runtime.mutableStateMapOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import kotlin.math.round

internal data class ClientUsage(val processes: Int, val available: Boolean, val cores: Double?, val rssMiB: Long)

/** One caller while UI is visible. Root helper batches every client's proc reads. */
internal object ClientResources {
    val clients = mutableStateMapOf<String, ClientUsage>()
    private var lastDisk = 0L
    private var disk = 0
    suspend fun refresh(model: AppModel) {
        val packages = withContext(Dispatchers.Main) { model.clients.map { it.pkg } }
        val text = Screens.stats(packages) ?: run {
            withContext(Dispatchers.Main) {
                clients.keys.retainAll(packages.toSet())
                for (p in packages) clients[p] = ClientUsage(0, false, null, 0)
                model.live = model.live.copy(cpuPct = -1)
            }
            return
        }
        val json = runCatching { JSONObject(text) }.getOrNull() ?: return
        val items = json.optJSONArray("clients") ?: return
        val values = HashMap<String, ClientUsage>()
        for (i in 0 until items.length()) {
            val row = items.optJSONObject(i) ?: continue
            val pkg = row.optString("package")
            if (pkg !in packages) continue
            values[pkg] = ClientUsage(row.optInt("processes"), row.optBoolean("available"),
                if (row.optBoolean("sampled")) round(row.optDouble("cores") * 100) / 100 else null,
                row.optLong("rssBytes") / (1024 * 1024))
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
}
