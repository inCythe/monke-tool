package com.monke.tool

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.Typeface
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// ---- Design tokens (same values as the web dashboard's style.css) ---------
internal val Ground = Color(0xFF14161A)
internal val Surface1 = Color(0xFF181B20)
internal val Surface2 = Color(0xFF1B1E24)
internal val Surface3 = Color(0xFF242830)
internal val Surface4 = Color(0xFF2C313B)
internal val Line = Color(0xFF2B3038)
internal val LineStrong = Color(0xFF3D4450)
internal val Fg = Color(0xFFECEEF2)
internal val Fg2 = Color(0xFFB9C0CC)
internal val Fg3 = Color(0xFF97A0AF)

/** Banana: brand, the main action and "you are here". Never a status. */
internal val Accent = Color(0xFFF2C744)
internal val OnAccent = Color(0xFF1D1804)
internal val Ok = Color(0xFF35C27E)
internal val Warn = Color(0xFFF08C2E)
internal val Err = Color(0xFFFF6B6B)
internal val Info = Color(0xFF5B9DF5)
internal val Idle = Color(0xFF6D7686)

/** Condensed system face for headings, the app's counterpart to the web one. */
internal val Display = FontFamily(
    Typeface(android.graphics.Typeface.create("sans-serif-condensed", android.graphics.Typeface.BOLD)),
)

internal val RADIUS = 10.dp
internal val RADIUS_SM = 8.dp
internal val RADIUS_PILL = 6.dp

internal val MICRO = 11.sp
internal val META = 12.sp
internal val BODY = 13.sp
internal val SUBTITLE = 15.sp
internal val TITLE = 18.sp
internal val METRIC = 21.sp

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

/** What an account's state means to the person watching it. */
internal enum class Tone(val color: Color) {
    Ok(com.monke.tool.Ok),
    Move(Info),
    Bad(Err),
    Idle(com.monke.tool.Idle),
}

/**
 * In game is fine, launching or teleporting is on its way, closed on purpose
 * is idle, and everything else (disconnected, banned, offline while
 * monitoring) needs a look. The dashboard's `stateTone` uses the same rule.
 */
internal fun toneOf(status: String, running: Boolean): Tone = when (status) {
    "In game", "Online" -> Tone.Ok
    "Launching", "Restarting", "Starting", "Teleporting" -> Tone.Move
    "Idle", "Open" -> Tone.Idle
    "Offline" -> if (running) Tone.Bad else Tone.Idle
    else -> Tone.Bad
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
