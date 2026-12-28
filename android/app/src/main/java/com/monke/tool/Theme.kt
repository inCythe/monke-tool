package com.monke.tool

import android.os.SystemClock
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// ---- Design tokens (described in DESIGN-NIGHT.md) --------------------------
internal val Night = Color(0xFF0D0B22)
internal val Chrome = Color(0xFF2B283E)
/** A panel or card on the scene. */
internal val Panel = Chrome.copy(alpha = 0.95f)
internal val Raised = Color(0xFF3C394D)
internal val Tile = Color(0xFF363349)
internal val Pill = Color(0xFF322F44)
internal val Fg = Color(0xFFFFFFFF)
internal val Fg2 = Color(0xFFCFCCDD)
internal val Fg3 = Color(0xFFA9A6BA)
/** Hairline between two rows of one panel. */
internal val Hair = Color(0x14FFFFFF)
internal val Ok = Color(0xFF45D483)
internal val Info = Color(0xFF7CC4FF)
internal val Warn = Color(0xFFFFB35C)
internal val Err = Color(0xFFFF8D95)
internal val ErrBack = Color(0xFF4A2B40)

/** An accent the person can choose, with the shades made from it. */
internal enum class AccentColor(val key: String, val label: String, val main: Color, val on: Color = Color.White) {
    Violet("violet", "Violet", Color(0xFF6B4BFF)),
    Blue("blue", "Blue", Color(0xFF2466F0)),
    Teal("teal", "Teal", Color(0xFF0B7F78)),
    Green("green", "Green", Color(0xFF1B7F45)),
    Orange("orange", "Orange", Color(0xFFBD4F16)),
    Pink("pink", "Pink", Color(0xFFCF2E78)),
    Banana("banana", "Banana", Color(0xFFF2C744), Color(0xFF1D1804));

    // A light accent needs less of everything, or white words on it are lost.
    private val light = on != Color.White
    val deep = lerp(main, Color.Black, if (light) 0.12f else 0.3f)
    val soft = if (key == "violet") Color(0xFFA9A9FF) else lerp(main, Color.White, if (light) 0.2f else 0.5f)
    val chosen = lerp(main, Chrome, 0.8f)
    val chosenHigh = lerp(main, Chrome, if (light) 0.7f else 0.55f)
}

/** What the person chose for the look. Everything that draws with it follows at once. */
internal object Style {
    var accent by mutableStateOf(AccentColor.Violet)
        private set
    /** Leaves behind the pages, else plain. */
    var leaves by mutableStateOf(true)
        private set
    private var pickedAt = 0L

    /** From the saved settings. A choice made a moment ago may not be saved yet, so it stays. */
    fun load(cfg: org.json.JSONObject) {
        if (pickedAt != 0L && SystemClock.elapsedRealtime() - pickedAt < 5_000) return
        accent = AccentColor.entries.find { it.key == cfg.optString("accent") } ?: AccentColor.Violet
        leaves = cfg.optString("background") != "plain"
    }

    fun pick(accent: AccentColor = this.accent, leaves: Boolean = this.leaves) {
        pickedAt = SystemClock.elapsedRealtime()
        this.accent = accent
        this.leaves = leaves
    }
}

internal val Accent: Color get() = Style.accent.main
internal val AccentDeep: Color get() = Style.accent.deep
internal val AccentSoft: Color get() = Style.accent.soft
internal val OnAccent: Color get() = Style.accent.on
internal val Chosen: Color get() = Style.accent.chosen
internal val ChosenHigh: Color get() = Style.accent.chosenHigh

/** Top left corner of the page. */
internal val RADIUS_PAGE = 14.dp
/** Panels and cards. */
internal val RADIUS = 12.dp
/** Buttons, fields and tiles. */
internal val RADIUS_SM = 10.dp
/** Small buttons and pictures. */
internal val RADIUS_XS = 8.dp

internal val MICRO = 11.sp
internal val META = 12.sp
internal val BODY = 13.sp
internal val SUBTITLE = 15.sp
internal val TAB = 14.sp
internal val TITLE = 18.sp
internal val PAGE = 23.sp

/**
 * Width class of the window, decided once at the top of the tree:
 * - Compact  (< 600 dp): portrait phone; pages at the bottom, clients in a row
 * - Medium   (< 900 dp): rail and top bar, meters on the page
 * - Expanded (>= 900 dp): meters in the top bar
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
            background = Night, surface = Chrome, primary = Accent,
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
    Idle(Fg3),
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
        l.startsWith("act") -> AccentSoft
        l.startsWith("info") -> Info
        else -> Fg2
    }
}
