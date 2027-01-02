package com.monke.tool

/** Kernel process identity prevents PID reuse/restarts from producing CPU spikes. */
internal data class ProcReading(val pid: Int, val start: Long, val ticks: Long, val rssPages: Long)
internal data class CpuReading(val total: Long, val idle: Long, val steal: Long = 0)
/** Device-wide shares, matching the denominator of the header meters. */
internal fun resourceShare(used: Double?, total: Double): Double? =
    used?.takeIf { it.isFinite() && it >= 0 && total.isFinite() && total > 0 }?.let { (it * 100 / total).coerceIn(0.0, 100.0) }
private val STAT_SPACES = Regex("\\s+")

internal fun parseProcStat(pid: Int, text: String): ProcReading? = runCatching {
    val end = text.lastIndexOf(')')
    require(end >= 0)
    val fields = text.substring(end + 1).trim().split(STAT_SPACES)
    ProcReading(pid, fields[19].toLong(), Math.addExact(fields[11].toLong(), fields[12].toLong()), fields[21].toLong().coerceAtLeast(0))
}.getOrNull()

internal fun parseCpuStat(text: String): CpuReading? = runCatching {
    val fields = text.lineSequence().first().trim().split(STAT_SPACES)
    require(fields[0] == "cpu" && fields.size >= 5)
    // guest/guest_nice are already included in user/nice; do not count them twice.
    val values = fields.drop(1).take(8).map(String::toLong)
    CpuReading(values.sum(), values[3] + values.getOrElse(4) { 0 }, values.getOrElse(7) { 0 })
}.getOrNull()

internal fun processCores(before: ProcReading?, after: ProcReading, elapsedMs: Long, hz: Long): Double? {
    if (before == null || before.pid != after.pid || before.start != after.start || elapsedMs <= 0 || hz <= 0 || after.ticks < before.ticks) return null
    return (after.ticks - before.ticks) * 1000.0 / hz / elapsedMs
}

internal fun cpuPercent(before: CpuReading?, after: CpuReading): Int? {
    if (before == null || after.total <= before.total || after.idle < before.idle || after.steal < before.steal) return null
    val total = after.total - before.total
    return ((total - (after.idle - before.idle) - (after.steal - before.steal)).coerceAtLeast(0) * 100.0 / total).toInt().coerceIn(0, 100)
}

internal fun cpuStealPercent(before: CpuReading?, after: CpuReading): Int? {
    if (before == null || after.total <= before.total || after.steal < before.steal) return null
    return ((after.steal - before.steal) * 100.0 / (after.total - before.total)).toInt().coerceIn(0, 100)
}
