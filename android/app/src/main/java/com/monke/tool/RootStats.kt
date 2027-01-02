package com.monke.tool

import android.app.ActivityManager
import android.os.SystemClock
import android.system.Os
import android.system.OsConstants
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** Runs in the existing system helper: one Binder request, no child shells. */
internal class RootStats {
    private var lastAt = 0L
    private var previous = emptyMap<Int, ProcReading>()
    private var previousCpu: CpuReading? = null
    private var previousOwnCpu = -1L
    private val hz = Os.sysconf(OsConstants._SC_CLK_TCK)
    private val page = Os.sysconf(OsConstants._SC_PAGESIZE)
    private val activity by lazy { Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null)!! }
    private val processesMethod by lazy { Class.forName("android.app.IActivityManager").getMethod("getRunningAppProcesses") }
    private val packageName = Regex("[A-Za-z][A-Za-z0-9_.]+")
    private val spaces = Regex("\\s+")
    private var inventoryAt = -1000L
    private var inventory = emptyList<ActivityManager.RunningAppProcessInfo>()
    @Suppress("UNCHECKED_CAST")
    private fun processInventory(): List<ActivityManager.RunningAppProcessInfo> {
        val now = SystemClock.elapsedRealtime()
        if (now - inventoryAt >= 500) {
            inventory = processesMethod.invoke(activity) as? List<ActivityManager.RunningAppProcessInfo> ?: error("No process inventory")
            inventoryAt = now
        }
        return inventory
    }

    @Synchronized fun running(packages: List<String>): String {
        val wanted = packages.filter { it.matches(packageName) }.take(128).toSet()
        val owners = HashMap<String, MutableSet<Int>>()
        for (process in processInventory()) if (process.pid > 0) {
            for (pkg in process.pkgList.orEmpty()) if (pkg in wanted) owners.getOrPut(pkg) { linkedSetOf() }.add(process.pid)
        }
        return owners.entries.joinToString(";") { (p, ids) -> "$p=${ids.joinToString(",")}" }
    }

    @Synchronized fun sample(packages: List<String>): String {
        val wanted = packages.filter { it.matches(packageName) }.take(128).toSet()
        val now = SystemClock.elapsedRealtime()
        val readings = HashMap<Int, ProcReading>()
        val members = HashMap<String, MutableList<ProcReading>>()
        val failures = HashSet<String>()
        val processResult = runCatching { if (wanted.isEmpty()) emptyList() else processInventory() }
        if (processResult.isFailure) failures.addAll(wanted)
        val processes = processResult.getOrDefault(emptyList())
        for (process in processes) {
            val owners = process.pkgList.orEmpty().filter { it in wanted }
            if (owners.isEmpty()) continue
            val read = runCatching { parseProcStat(process.pid, File("/proc/${process.pid}/stat").readText()) }.getOrNull()
            if (read == null) { failures.addAll(owners); continue }
            readings[process.pid] = read
            owners.forEach { members.getOrPut(it) { ArrayList() }.add(read) }
        }
        val clients = JSONArray()
        for (pkg in wanted) {
            val values = members[pkg].orEmpty().distinctBy { it.pid }
            val cpu = values.map { processCores(previous[it.pid], it, now - lastAt, hz) }
            clients.put(JSONObject().put("package", pkg).put("processes", values.size)
                .put("available", pkg !in failures).put("sampled", values.isNotEmpty() && cpu.all { it != null })
                .put("cores", cpu.filterNotNull().sum()).put("rssBytes", values.sumOf { it.rssPages } * page))
        }
        val cpuText = runCatching { File("/proc/stat").readText() }.getOrDefault("")
        val globalCpu = parseCpuStat(cpuText)
        val cpuCount = cpuText.lineSequence().count { it.startsWith("cpu") && it.getOrNull(3)?.isDigit() == true }
        val memory = runCatching { File("/proc/meminfo").useLines { lines -> lines.mapNotNull {
            val f = it.split(spaces); f.getOrNull(1)?.toLongOrNull()?.let { n -> f[0].removeSuffix(":") to n }
        }.toMap() } }.getOrDefault(emptyMap())
        val total = memory["MemTotal"] ?: 0
        val available = memory["MemAvailable"] ?: ((memory["MemFree"] ?: 0) + (memory["Buffers"] ?: 0) + (memory["Cached"] ?: 0))
        val ownCpu = android.os.Process.getElapsedCpuTime()
        val ownPercent = if (previousOwnCpu >= 0 && now > lastAt && cpuCount > 0) resourceShare((ownCpu - previousOwnCpu).toDouble() / (now - lastAt), cpuCount.toDouble()) else null
        val answer = JSONObject().put("clients", clients).put("at", now).put("cpuPct", globalCpu?.let { cpuPercent(previousCpu, it) } ?: -1)
            .put("stealPct", globalCpu?.let { cpuStealPercent(previousCpu, it) } ?: -1).put("helperCpuPct", ownPercent ?: JSONObject.NULL)
            .put("memTotalKb", total).put("memUsedKb", (total - available).coerceAtLeast(0)).put("cpuCount", cpuCount)
        previous = readings; previousCpu = globalCpu; lastAt = now; previousOwnCpu = ownCpu
        return answer.toString()
    }
}
