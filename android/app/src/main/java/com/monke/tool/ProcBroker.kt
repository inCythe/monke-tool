package com.monke.tool

import android.content.Context
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.os.Process
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** Optional fallback: one small native root process, one batched request, no per-poll su. */
internal object ProcBroker {
    private var socket: LocalSocket? = null
    private var reader: java.io.BufferedReader? = null
    private var triedAt = 0L
    private var previous = emptyMap<Int, ProcReading>()
    private var at = 0L
    var needed = false
    var problem = ""
        private set
    var trimStatus = ""
        private set

    @Synchronized fun sample(ctx: Context, packages: List<String>, trim: JSONObject? = null, memoryObserve: Boolean = false, updateBaseline: Boolean = true): JSONArray? = runCatching {
        val uids = packages.take(128).mapNotNull { pkg ->
            runCatching { pkg to ctx.packageManager.getApplicationInfo(pkg, 0).uid }.getOrNull()
        }.toMap()
        if (socket == null) {
            val path = File(ctx.filesDir, "monke-proc.sock").path
            fun connect(): Boolean = runCatching {
                val s = LocalSocket()
                try { s.connect(LocalSocketAddress(path, LocalSocketAddress.Namespace.FILESYSTEM)); s.soTimeout = 3000 }
                catch (e: Exception) { s.close(); throw e }
                socket = s; reader = s.inputStream.bufferedReader(); true
            }.getOrDefault(false)
            if (!connect()) {
                val now = SystemClock.elapsedRealtime()
                check(triedAt == 0L || now - triedAt >= 10_000) { "Root stats helper is starting" }
                triedAt = now
                val exe = File(ctx.filesDir, "monke-proc")
                ctx.assets.open("monke-proc").use { input -> exe.outputStream().use { input.copyTo(it) } }
                exe.setReadable(false, false); exe.setReadable(true, true)
                val err = Native.startStatsBroker(exe.path, path, Process.myUid(), BuildConfig.VERSION_CODE)
                check(err.isEmpty()) { "Root stats helper could not start" }
                var ready = false
                repeat(20) { if (!ready) { Thread.sleep(100); ready = connect() } }
                check(ready) { "Root stats socket unavailable" }
            }
        }
        val request = JSONObject().put("uids", JSONArray(uids.values.distinct()))
        if (trim != null) request.put("trim", trim)
        if (memoryObserve) request.put("memoryObserve", true)
        socket!!.soTimeout = if (trim != null) 8_000 else 3_000
        socket!!.outputStream.write((request.toString() + "\n").toByteArray(Charsets.UTF_8))
        val raw = reader!!.readLine() ?: error("Root stats helper disconnected")
        check(raw.length < 2_000_000) { "Stats response too large" }
        val answer = JSONObject(raw); val hz = answer.getLong("hz"); val page = answer.getLong("page")
        if (trim != null) trimStatus = answer.optJSONObject("trim")?.optString("status").orEmpty()
        check(hz > 0 && page > 0)
        val readings = HashMap<Int, ProcReading>()
        val members = HashMap<Int, MutableList<ProcReading>>()
        val rows = answer.getJSONArray("processes")
        for (i in 0 until rows.length()) {
            val row = rows.getJSONObject(i); val uid = row.getInt("uid")
            if (uid !in uids.values) continue
            val reading = parseProcStat(row.getInt("pid"), row.getString("stat")) ?: continue
            readings[reading.pid] = reading; members.getOrPut(uid) { ArrayList() }.add(reading)
        }
        val denied = answer.optJSONArray("denied")?.let { a -> (0 until a.length()).map { a.getInt(it) }.toSet() }.orEmpty()
        val now = SystemClock.elapsedRealtime()
        val result = JSONArray()
        for (pkg in packages.take(128)) {
            val uid = uids[pkg]
            if (uid == null) { result.put(JSONObject().put("package", pkg).put("available", false).put("reason", "Client package unavailable")); continue }
            val values = members[uid].orEmpty()
            val cpu = values.map { processCores(previous[it.pid], it, now - at, hz) }
            val unique = uids.values.count { it == uid } == 1
            result.put(JSONObject().put("package", pkg).put("available", uid !in denied && unique)
                .put("reason", if (!unique) "Shared app UID" else if (uid in denied) "Root proc access denied" else "")
                .put("processes", values.size).put("sampled", values.isNotEmpty() && cpu.all { it != null })
                .put("pids", JSONArray(values.map { it.pid }))
                .put("cores", cpu.filterNotNull().sum()).put("rssBytes", values.sumOf { it.rssPages } * page))
        }
        if (updateBaseline) { previous = readings; at = now }
        problem = ""
        result
    }.getOrElse {
        runCatching { socket?.close() }; socket = null; reader = null
        if (updateBaseline) { previous = emptyMap(); at = 0 }
        problem = it.message?.take(80) ?: "Root stats unavailable"
        null
    }
}
