package com.monke.tool

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// ---- Design tokens (same values as the egui desktop build) ----------------
internal val Ground = Color(0xFF0A0A0A)
internal val Surface1 = Color(0xFF111111)
internal val Surface2 = Color(0xFF171717)
internal val Surface3 = Color(0xFF212121)
internal val Surface4 = Color(0xFF2A2A2A)
internal val Line = Color(0xFF262626)
internal val Fg = Color(0xFFEDEDED)
internal val Fg2 = Color(0xFFB4B4B4)
internal val Fg3 = Color(0xFF8A8A8A)
internal val Accent = Color(0xFFF5F5F5)
internal val OnAccent = Color(0xFF0A0A0A)
internal val Ok = Color(0xFF4ADE80)
internal val Warn = Color(0xFFFBBF24)
internal val Err = Color(0xFFF87171)
internal val Info = Color(0xFF60A5FA)

internal val RADIUS = 14.dp
internal val RADIUS_SM = 10.dp
internal val RADIUS_PILL = 6.dp

internal val MICRO = 11.sp
internal val META = 12.sp
internal val BODY = 13.sp
internal val SUBTITLE = 15.sp
internal val TITLE = 20.sp
internal val METRIC = 24.sp

/**
 * Width class of the window, decided once at the top of the tree:
 * - Compact  (< 600 dp): portrait phone; bottom navigation, stacked rows
 * - Medium   (< 900 dp): icon rail, two-column grids
 * - Expanded (>= 900 dp): full sidebar, single-line account rows
 * The 1600x900 / sw540 landscape default lands at about 960 x 540 dp.
 */
internal enum class WidthClass { Compact, Medium, Expanded }

internal fun widthClassOf(width: Dp): WidthClass = when {
    width < 600.dp -> WidthClass.Compact
    width < 900.dp -> WidthClass.Medium
    else -> WidthClass.Expanded
}

internal val LocalWidthClass = compositionLocalOf { WidthClass.Expanded }

/** Short windows (landscape phones are ~540 dp tall) get tighter spacing. */
internal val LocalShort = compositionLocalOf { false }

@Composable
internal fun MonkeTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            background = Ground, surface = Surface1, primary = Accent,
            onPrimary = OnAccent, onBackground = Fg, onSurface = Fg,
        ),
        content = content,
    )
}

/** Colour for an account status label coming from the engine. */
internal fun statusColor(status: String): Color = when {
    status.contains("teleport", true) -> Info
    status.contains("background", true) -> Warn
    status.contains("game", true) -> Ok
    status.contains("launch", true) || status.contains("restart", true) || status.contains("start", true) -> Info
    status.contains("disconnect", true) -> Warn
    status.contains("offline", true) ||
        status.contains("fail", true) ||
        status.contains("banned", true) ||
        status.contains("error", true) -> Err
    else -> Fg3
}

/** Colour for a log level tag (INFO, OK, WARN, ERR, ACT). */
internal fun levelColor(level: String): Color {
    val l = level.trim().lowercase()
    return when {
        l.startsWith("err") -> Err
        l.startsWith("warn") -> Warn
        l.startsWith("ok") -> Ok
        l.startsWith("act") -> Accent
        l.startsWith("info") -> Info
        else -> Fg2
    }
}
