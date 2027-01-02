package com.monke.tool

/** Minimum card size includes every action even with short cards or no pictures. */
internal fun cardMinimumHeight(count: Int, side: Boolean, pictures: Boolean, icons: Boolean): Int {
    val n = count.coerceAtLeast(1)
    if (side) {
        val button = if (pictures) 26 else 20
        val gap = if (pictures) 4 else 2
        return maxOf(if (pictures) 192 else 148, n * button + (n - 1) * gap + 24)
    }
    val columns = if (icons) 6 else 3
    val rows = (n + columns - 1) / columns
    return maxOf(if (pictures) 192 else 148, 144 + rows * 28 + (rows - 1) * 5)
}

internal enum class HeadlessPhase { Normal, Starting, Active, Waiting, Missing, Unsupported, Unavailable }
internal data class VisualSample(val pid: Int, val at: Long, val prepare: Long, val draw: Long, val skippedPrepare: Long, val skippedDraw: Long)
internal data class HeadlessReport(val phase: HeadlessPhase, val label: String, val detail: String = "", val at: Long = 0)
internal data class HeadlessWarmup(val pid: Int, val since: Long, val normalStart: Long = 0)
internal fun compatibleHeadlessReady(warmup: HeadlessWarmup?, sample: VisualSample?, now: Long, delayMs: Long = 30_000, prepareCalls: Long = 120): Boolean =
    warmup != null && sample != null && warmup.pid == sample.pid && now >= warmup.since &&
        now - warmup.since >= delayMs.coerceAtLeast(0) &&
        sample.prepare - sample.skippedPrepare - warmup.normalStart >= prepareCalls.coerceAtLeast(0)

internal fun visualReport(previous: VisualSample?, current: VisualSample, background: Boolean, reduced: Boolean, attached: Boolean, unsupported: Boolean, error: Int): HeadlessReport {
    if (unsupported) return HeadlessReport(HeadlessPhase.Unsupported, "Headless unsupported", "Adapter error $error")
    if (!background) return HeadlessReport(HeadlessPhase.Normal, "Drawing restored", "Live client open")
    if (!attached) return HeadlessReport(HeadlessPhase.Starting, "Headless initializing", "Waiting for the render view")
    val valid = previous != null && current.pid > 0 && previous.pid == current.pid &&
        current.prepare >= 0 && current.draw >= 0 && current.skippedPrepare >= 0 && current.skippedDraw >= 0 &&
        current.at > previous.at && current.at - previous.at <= 6000 &&
        current.prepare >= previous.prepare && current.draw >= previous.draw &&
        current.skippedPrepare >= previous.skippedPrepare && current.skippedDraw >= previous.skippedDraw &&
        current.skippedPrepare <= current.prepare && current.skippedDraw <= current.draw
    if (reduced && valid && previous != null) {
        val prepare = current.skippedPrepare - previous.skippedPrepare
        val draw = current.skippedDraw - previous.skippedDraw
        if (prepare > 0 && draw > 0) {
            val seconds = (current.at - previous.at) / 1000.0
            return HeadlessReport(HeadlessPhase.Active, "Headless active", java.util.Locale.ROOT.let { java.lang.String.format(it, "%.0f prepare/s · %.0f draw/s skipped", prepare / seconds, draw / seconds) })
        }
    }
    return HeadlessReport(HeadlessPhase.Waiting, "Headless requested", "Waiting for new visual skips")
}

/** A successful live-process inventory works even with monitoring switched off. */
internal fun headlessTargets(live: Set<String>?, monitored: Set<String>, selected: String?): Map<String, Boolean> =
    (live ?: monitored).associateWith { it != selected }

internal fun freshHeadless(report: HeadlessReport, now: Long): Boolean = now >= report.at && now - report.at <= 6000
