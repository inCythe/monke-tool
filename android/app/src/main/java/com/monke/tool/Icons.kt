package com.monke.tool

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * Lucide icons (24 x 24 viewBox, 2 px round strokes), the same set the
 * desktop build draws from engine/icons. Circles and rects are written as
 * path data so one parser handles everything; no icon font or extra
 * dependency is needed.
 */
internal enum class Ico(private vararg val paths: String) {
    Home(
        "M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8",
        "M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
    ),
    Users(
        "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2",
        "M16 3.128a4 4 0 0 1 0 7.744",
        "M22 21v-2a4 4 0 0 0-3-3.87",
        "M5 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0",
    ),
    Settings(
        "M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915",
        "M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
    ),
    Activity("M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"),
    Play("M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"),
    Start(
        "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z",
        "M9 9.003a1 1 0 0 1 1.517-.859l4.997 2.997a1 1 0 0 1 0 1.718l-4.997 2.997A1 1 0 0 1 9 14.996z",
    ),
    Stop(
        "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z",
        "M9 9h6v6H9z",
    ),
    Rotate("M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8", "M21 3v5h-5"),
    Refresh(
        "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8", "M21 3v5h-5",
        "M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16", "M8 16H3v5",
    ),
    X("M18 6 6 18", "m6 6 12 12"),
    Shirt("M20.38 3.46 16 2a4 4 0 0 1-8 0L3.62 3.46a2 2 0 0 0-1.34 2.23l.58 3.47a1 1 0 0 0 .99.84H6v10c0 1.1.9 2 2 2h8a2 2 0 0 0 2-2V10h2.15a1 1 0 0 0 .99-.84l.58-3.47a2 2 0 0 0-1.34-2.23z"),
    Undo("M9 14 4 9l5-5", "M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5 5.5 5.5 0 0 1-5.5 5.5H11"),
    LogOut("m16 17 5-5-5-5", "M21 12H9", "M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"),
    Trash("M3 6h18", "M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6", "M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2", "M10 11v6", "M14 11v6"),
    Scan("M3 7V5a2 2 0 0 1 2-2h2", "M17 3h2a2 2 0 0 1 2 2v2", "M21 17v2a2 2 0 0 1-2 2h-2", "M7 21H5a2 2 0 0 1-2-2v-2", "M7 12h10"),
    Alert("m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3", "M12 9v4", "M12 17h.01"),
    Panel("M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M9 3v18"),
    Grid("M4 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z", "M15 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z", "M15 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z", "M4 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z"),
    Plus("M5 12h14", "M12 5v14"),
    Lock("M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2z", "M7 11V7a5 5 0 0 1 10 0v4"),
    Copy("M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2z", "M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"),
    Download("M12 15V3", "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4", "m7 10 5 5 5-5"),
    Check("M20 6 9 17l-5-5"),
    Phone("M8 2h8a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z", "M12 18h.01"),
    Power("M12 2v10", "M18.4 6.6a9 9 0 1 1-12.77.04"),
    Bell(
        "M10.268 21a2 2 0 0 0 3.464 0",
        "M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326",
    ),
    Skull(
        "m12.5 17-.5-1-.5 1h1z", "M15 22a1 1 0 0 0 1-1v-1a2 2 0 0 0 1.56-3.25 8 8 0 1 0-11.12 0A2 2 0 0 0 8 20v1a1 1 0 0 0 1 1z",
        "M14 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0", "M8 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
    ),
    User("M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2", "M8 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0"),
    Clock("M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0", "M12 6v6l4 2"),
    Rocket(
        "M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z",
        "m12 15-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z",
        "M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0", "M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5",
    ),
    Picture(
        "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z",
        "M7 9a2 2 0 1 0 4 0a2 2 0 1 0-4 0", "m21 15-3.09-3.09a2 2 0 0 0-2.82 0L6 21",
    ),
    Gamepad("M6 11h4", "M8 9v4", "M15 12h.01", "M18 10h.01", "M17.32 5H6.68a4 4 0 0 0-3.978 3.59l-.6 6A3 3 0 0 0 5.09 18c.83 0 1.6-.4 2.08-1.08L8 16h8l.83.92A2.6 2.6 0 0 0 18.91 18a3 3 0 0 0 2.99-3.41l-.6-6A4 4 0 0 0 17.32 5z");

    /** Read once, however many buttons have this icon. Main thread. */
    val shape: Path by lazy(LazyThreadSafetyMode.NONE) { Path().apply { paths.forEach { addPath(PathParser().parsePathString(it).toPath()) } } }
}

private val PEN = Stroke(width = 2f, cap = StrokeCap.Round, join = StrokeJoin.Round)

/** The logo's strokes: an M that is a monkey's face. In a field of 108 x 108. */
internal const val LOGO_M = "M42.5,77.2C36.5,73.8 34,69 34,62V46.5A10,10 0 0,1 54,46.5V61M54,46.5A10,10 0 0,1 74,46.5V62C74,69 71.5,73.8 65.5,77.2"
private const val LOGO_EARS = "M31,48.5A6.7,6.7 0 1,0 31,61.5M77,48.5A6.7,6.7 0 1,1 77,61.5"
private val logoM by lazy(LazyThreadSafetyMode.NONE) { PathParser().parsePathString(LOGO_M).toPath() }
private val logoEars by lazy(LazyThreadSafetyMode.NONE) { PathParser().parsePathString(LOGO_EARS).toPath() }
private val GOLD = Brush.linearGradient(0f to Color(0xFFFFEB8A), 0.45f to Color(0xFFFFC83A), 1f to Color(0xFFFF7D33), start = Offset(28f, 28f), end = Offset(80f, 82f))

/** The logo without its box, [width] wide and 0.75 of that high. [ghost]: only a hint of it, in this colour.
 *  The hint is faded as a whole: see-through strokes would show where the ears lie over the M. */
@Composable
internal fun Logo(width: Dp, ghost: Color? = null) {
    val faded = if (ghost == null) Modifier else Modifier.graphicsLayer { alpha = ghost.alpha }
    Canvas(Modifier.size(width, width * 0.75f).then(faded)) {
        val k = size.width / 72f
        withTransform({ scale(k, k, Offset.Zero); translate(-18f, -30f) }) {
            val color = ghost?.let { SolidColor(it.copy(alpha = 1f)) } ?: GOLD
            drawPath(logoEars, color, style = Stroke(6.5f, cap = StrokeCap.Round))
            drawPath(logoM, color, style = Stroke(9f, cap = StrokeCap.Round))
            if (ghost == null) for (x in floatArrayOf(44f, 64f)) drawCircle(Color.White, 3.7f, Offset(x, 53f))
        }
    }
}

@Composable
internal fun Icon(icon: Ico, tint: Color, size: Dp = 18.dp, modifier: Modifier = Modifier) {
    Canvas(modifier.size(size)) {
        val k = this.size.minDimension / 24f
        withTransform({ scale(k, k, pivot = Offset.Zero) }) {
            drawPath(icon.shape, tint, style = PEN)
        }
    }
}
