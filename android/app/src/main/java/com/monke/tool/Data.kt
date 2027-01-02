package com.monke.tool

/*
 * Plain data read from the engine over JNI. Every reader swallows errors and
 * returns an empty value: a failed poll must never crash the UI.
 */

internal data class Stat(
    val online: Int = 0,
    val total: Int = 0,
    val rejoins: Int = 0,
    val running: Boolean = false,
    val uptimeSecs: Int = 0,
)

internal data class Acc(
    val user: String,
    val status: String,
    val uptime: String,
    val pkg: String,
    val exec: String = "",
    val timer: String = "",
    val userId: String = "",
    /** The client's app is running, whatever the account's status says. */
    val open: Boolean = false,
    /** See [Client.outside]. */
    val outside: Boolean = false,
    /** See [Client.fps]. */
    val fps: Int = 0,
    /** Monitoring looks after it right now. */
    val watched: Boolean = false,
    /** Stopped by its own button, so monitoring leaves it out. */
    val skipped: Boolean = false,
)

internal data class LogLine(val at: String, val level: String, val msg: String)

internal data class LiveTel(val usedMb: Int = 0, val totalMb: Int = 0, val ramPct10: Int = 0, val cpuPct: Int = -1, val diskPct: Int = 0)

/** [full] is what it counted from. Countdown anchored to the last timer value the engine sent; the UI ticks it
 *  locally so it counts down smoothly instead of jumping every poll. */
internal data class TimerBase(val kind: String, val secs: Int, val at: Long, val full: Int = secs)

private const val RS = '\u001e'
private const val US = '\u001f'

internal fun readStat(): Stat {
    val p = runCatching { Native.status() }.getOrDefault("")
        .split("|").mapNotNull { it.trim().toIntOrNull() }
    return if (p.size >= 4) Stat(p[0], p[1], p[2], p[3] == 1, p.getOrNull(4) ?: 0) else Stat()
}

/** In the order of the clients: A, B, C, … */
internal fun readAccounts(): List<Acc> =
    runCatching { Native.accounts() }.getOrDefault("")
        .split(RS).filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split(US)
            if (f.size >= 4) {
                Acc(f[0], f[1], f[2], f[3], f.getOrNull(4)?.trim().orEmpty(), f.getOrNull(5)?.trim().orEmpty(), open = f.getOrNull(6)?.trim() == "1", outside = f.getOrNull(7)?.trim() == "1", fps = f.getOrNull(8)?.trim()?.toIntOrNull() ?: 0,
                    watched = f.getOrNull(9)?.trim() == "1", skipped = f.getOrNull(10)?.trim() == "1")
            } else {
                null
            }
        }.sortedBy { it.pkg }

/** Clients nobody is signed in to. */
internal fun readOthers(): List<Client> =
    runCatching { Native.otherClients() }.getOrDefault("")
        .split(RS).filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split(US)
            if (f.size >= 2) Client(f[0], null, f[1], open = f[1] != "Closed", outside = f.getOrNull(2)?.trim() == "1") else null
        }

internal fun readFound(): List<Acc> =
    runCatching { Native.detectAccounts() }.getOrDefault("")
        .split(RS).filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split(US)
            if (f.size >= 3) Acc(user = f[0], status = "Available", uptime = "", pkg = f[2], userId = f[1]) else null
        }

internal fun readLogs(): List<LogLine> =
    runCatching { Native.logs() }.getOrDefault("")
        .split(RS).filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split(US)
            if (f.size >= 3) LogLine(f[0], f[1].trim(), f[2]) else null
        }

internal fun readLiveTel(): LiveTel {
    val p = runCatching { Native.liveTelemetry() }.getOrDefault("").split("|")
    fun n(i: Int) = p.getOrNull(i)?.trim()?.toIntOrNull() ?: 0
    val disk = runCatching {
        val s = android.os.StatFs(android.os.Environment.getDataDirectory().path)
        (100 - s.availableBytes * 100 / s.totalBytes).toInt()
    }.getOrDefault(0)
    return LiveTel(n(0), n(1), n(2), n(3), disk)
}

/** Monitoring session uptime label: 1h 2m / 5m 12s / 12s. */
internal fun fmtSession(secs: Int): String {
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

private val TIMER_SECS = Regex("([0-9]+)s")

/** Seconds and kind ("exec", "launch", "teleport") of an engine timer label. */
internal fun parseTimer(timer: String): Pair<String, Int>? {
    if (timer.isBlank()) return null
    val secs = TIMER_SECS.find(timer)?.groupValues?.get(1)?.toIntOrNull() ?: return null
    val kind = if (timer.startsWith("exec")) "exec" else timer.substringBefore(' ')
    return kind to secs
}

/**
 * Keep each account's local countdown anchor unless the engine's value moved
 * by more than a few seconds (a new timer), so pills do not flicker per poll.
 */
internal fun nextTimerBases(prev: Map<String, TimerBase>, accs: List<Acc>, now: Long): Map<String, TimerBase> {
    val out = HashMap<String, TimerBase>()
    for (a in accs) {
        val (kind, secs) = parseTimer(a.timer) ?: continue
        val old = prev[a.user]
        out[a.user] = if (old != null && old.kind == kind) {
            val remaining = ((old.at + old.secs * 1000L - now).coerceAtLeast(0L) / 1000L).toInt()
            when {
                kotlin.math.abs(secs - remaining) <= 4 -> old
                secs > remaining -> TimerBase(kind, secs, now)
                else -> TimerBase(kind, secs, now, old.full)
            }
        } else {
            TimerBase(kind, secs, now)
        }
    }
    return out
}

/** A published version of Monke. */
internal data class Version(val code: Int, val name: String, val mb: Long, val notes: String)

/** From 0.6.2 on Monke can update itself. */
internal const val FIRST_WITH_UPDATE = 15

internal fun readVersions(json: String): List<Version> = runCatching {
    val all = org.json.JSONArray(json)
    List(all.length()) { i ->
        val o = all.getJSONObject(i)
        Version(o.getInt("code"), o.getString("name"), o.optLong("size") / 1_000_000, o.optString("notes"))
    }
}.getOrDefault(emptyList())
