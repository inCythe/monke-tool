package com.monke.tool

import android.os.SystemClock
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.DeviceFontFamilyName
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import org.json.JSONObject

// ---- Design tokens (described in DESIGN-NIGHT.md) --------------------------

/**
 * The colour of everything that is not an accent. All grounds have the lightness of the first one,
 * so words are as readable on each of them.
 */
internal enum class Ground(val key: String, val label: String, private val hue: Float, private val strength: Float, private val light: Float = 1f) {
    Night("night", "Night", 248f, 1f),
    Ocean("ocean", "Ocean", 212f, 1.15f),
    Jungle("jungle", "Jungle", 155f, 0.9f),
    Ember("ember", "Ember", 16f, 0.9f),
    Berry("berry", "Berry", 322f, 0.95f),
    Graphite("graphite", "Graphite", 220f, 0.2f),
    Black("black", "Black", 240f, 0.15f, 0.5f);

    /** A shade of this ground: [s] and [l] are saturation and lightness in the first one. */
    fun shade(s: Float, l: Float) = Color.hsl(hue, (s * strength).coerceAtMost(1f), l * light)

    val night = if (light < 1f) Color.Black else shade(0.51f, 0.09f)
    val chrome = shade(0.216f, 0.2f)
    val raised = shade(0.15f, if (light < 1f) 0.31f else 0.263f)
    val tile = shade(0.177f, 0.243f)
    val pill = shade(0.18f, 0.225f)
}

/** An accent the person can choose. The same [key] is the same accent. */
internal class AccentColor(val key: String, val label: String, val main: Color, val on: Color = Color.White) {
    // A light accent needs less of everything, or white words on it are lost.
    val light = on != Color.White
    val deep = lerp(main, Color.Black, if (light) 0.12f else 0.3f)
    val soft = if (key == "violet") Color(0xFFA9A9FF) else lerp(main, Color.White, if (light) 0.2f else 0.5f)

    override fun equals(other: Any?) = other is AccentColor && other.key == key
    override fun hashCode() = key.hashCode()

    companion object {
        val Violet = AccentColor("violet", "Violet", Color(0xFF6B4BFF))
        val Blue = AccentColor("blue", "Blue", Color(0xFF2466F0))
        val Teal = AccentColor("teal", "Teal", Color(0xFF0B7F78))
        val Green = AccentColor("green", "Green", Color(0xFF1B7F45))
        val Orange = AccentColor("orange", "Orange", Color(0xFFBD4F16))
        val Red = AccentColor("red", "Red", Color(0xFFD22F3D))
        val Pink = AccentColor("pink", "Pink", Color(0xFFCF2E78))
        val Banana = AccentColor("banana", "Banana", Color(0xFFF2C744), Color(0xFF1D1804))
        val entries = listOf(Violet, Blue, Teal, Green, Orange, Red, Pink, Banana)

        /** Any colour of the rainbow, as light as it can be with white words on it. */
        fun ofHue(hue: Int): AccentColor {
            val h = hue.coerceIn(0, 359)
            var l = 0.66f
            while (l > 0.2f && 1.05f / (Color.hsl(h.toFloat(), 0.72f, l).luminance() + 0.05f) < 4.6f) l -= 0.01f
            return AccentColor("hue:$h", "Own", Color.hsl(h.toFloat(), 0.72f, l))
        }

        fun of(key: String): AccentColor =
            entries.find { it.key == key } ?: key.removePrefix("hue:").takeIf { it != key }?.toIntOrNull()?.let(::ofHue) ?: Violet
    }

    /** The hue of an own colour, else null. */
    val hue: Int? get() = key.removePrefix("hue:").takeIf { it != key }?.toIntOrNull()
}

/** The letters of the app. The phone has all of them. */
internal enum class Letters(val key: String, val label: String, val family: FontFamily?) {
    Normal("normal", "Normal", null),
    Narrow("narrow", "Narrow", onPhone("sans-serif-condensed")),
    Casual("casual", "Casual", onPhone("casual")),
    Serif("serif", "Serif", FontFamily.Serif),
    Mono("mono", "Typewriter", FontFamily.Monospace),
}

private fun onPhone(name: String) =
    FontFamily(listOf(FontWeight.Normal, FontWeight.Medium, FontWeight.SemiBold, FontWeight.Bold).map { Font(DeviceFontFamilyName(name), it) })

/** Everything the person can choose about the look. The defaults are Monke's own look. */
internal data class Skin(
    val accent: AccentColor = AccentColor.Violet,
    val backdrop: Backdrop = Backdrop.Leaves,
    val ground: Ground = Ground.Night,
    /** Corners, in percent of the usual ones. */
    val round: Int = 100,
    /** How solid panels are, in percent. */
    val panel: Int = 95,
    /** How dark an own picture gets, in percent. */
    val dim: Int = 55,
    /** When the own picture was chosen; another one is another number. */
    val picture: Long = 0,
    val letters: Letters = Letters.Normal,
    val text: Int = 100,
    val size: Int = 100,
    val motion: Boolean = true,
    /** Cards beside each other, 0: as many as fit well. */
    val columns: Int = 0,
    /** Clients that need a look come first. */
    val troubleFirst: Boolean = false,
    val buttonsLeft: Boolean = false,
    val appNames: Boolean = true,
    val meters: Boolean = true,
    val tiles: Boolean = true,
) {
    /** The part of the settings that has a key of its own in the engine is not in here. */
    fun toJson(): JSONObject = JSONObject()
        .put("ground", ground.key).put("round", round).put("panel", panel).put("dim", dim).put("picture", picture)
        .put("letters", letters.key).put("text", text).put("size", size).put("motion", motion).put("columns", columns)
        .put("trouble_first", troubleFirst).put("buttons_left", buttonsLeft)
        .put("app_names", appNames).put("meters", meters).put("tiles", tiles)

    companion object {
        /** Whatever is missing or out of range in the settings gets its usual value. */
        fun of(cfg: JSONObject): Skin {
            val o = cfg.optJSONObject("look") ?: JSONObject()
            val d = Skin()
            fun n(name: String, usual: Int, range: IntRange) = o.optInt(name, usual).let { if (it in range) it else usual }
            return Skin(
                accent = AccentColor.of(cfg.optString("accent")),
                backdrop = Backdrop.entries.find { it.key == cfg.optString("background") } ?: d.backdrop,
                ground = Ground.entries.find { it.key == o.optString("ground") } ?: d.ground,
                round = n("round", d.round, 0..200),
                panel = n("panel", d.panel, 60..100),
                dim = n("dim", d.dim, 0..90),
                picture = o.optLong("picture", 0),
                letters = Letters.entries.find { it.key == o.optString("letters") } ?: d.letters,
                text = n("text", d.text, 80..140),
                size = n("size", d.size, 70..140),
                motion = o.optBoolean("motion", d.motion),
                columns = n("columns", d.columns, 0..4),
                troubleFirst = o.optBoolean("trouble_first", d.troubleFirst),
                buttonsLeft = o.optBoolean("buttons_left", d.buttonsLeft),
                appNames = o.optBoolean("app_names", d.appNames),
                meters = o.optBoolean("meters", d.meters),
                tiles = o.optBoolean("tiles", d.tiles),
            )
        }
    }
}

/** What the person chose for the look. Everything that draws with it follows at once. */
internal object Style {
    var skin by mutableStateOf(Skin())
        private set
    private var pickedAt = 0L

    /** From the saved settings. A choice made a moment ago may not be saved yet, so it stays. */
    fun load(cfg: JSONObject) {
        if (pickedAt != 0L && SystemClock.elapsedRealtime() - pickedAt < 5_000) return
        skin = Skin.of(cfg)
    }

    fun pick(skin: Skin) {
        pickedAt = SystemClock.elapsedRealtime()
        this.skin = skin
    }
}

internal val Night: Color get() = Style.skin.ground.night
internal val Chrome: Color get() = Style.skin.ground.chrome
/** A panel or card on the scene. */
internal val Panel: Color get() = Chrome.copy(alpha = Style.skin.panel / 100f)
internal val Raised: Color get() = Style.skin.ground.raised
internal val Tile: Color get() = Style.skin.ground.tile
internal val Pill: Color get() = Style.skin.ground.pill
internal val Fg = Color(0xFFFFFFFF)
internal val Fg2 = Color(0xFFCFCCDD)
internal val Fg3 = Color(0xFFA9A6BA)
/** Hairline between two rows of one panel. */
internal val Hair = Color(0x14FFFFFF)
internal val Ok = Color(0xFF45D483)
internal val Info = Color(0xFF7CC4FF)
internal val Warn = Color(0xFFFFB35C)
internal val Err = Color(0xFFFF8D95)
internal val ErrBack: Color get() = lerp(Color(0xFFC03048), Chrome, 0.78f)

internal val Accent: Color get() = Style.skin.accent.main
internal val AccentDeep: Color get() = Style.skin.accent.deep
internal val AccentSoft: Color get() = Style.skin.accent.soft
internal val OnAccent: Color get() = Style.skin.accent.on
internal val Chosen: Color get() = lerp(Accent, Chrome, 0.8f)
internal val ChosenHigh: Color get() = lerp(Accent, Chrome, if (Style.skin.accent.light) 0.7f else 0.55f)

private fun rounded(usual: Float): Dp = (usual * Style.skin.round / 100f).dp

/** Top left corner of the page. */
internal val RADIUS_PAGE: Dp get() = rounded(14f)
/** Panels and cards. */
internal val RADIUS: Dp get() = rounded(12f)
/** Buttons, fields and tiles. */
internal val RADIUS_SM: Dp get() = rounded(10f)
/** Small buttons and pictures. */
internal val RADIUS_XS: Dp get() = rounded(8f)

/** How something moves for [ms], or not at all if the person wants none of that. */
internal fun <T> moving(ms: Int): FiniteAnimationSpec<T> = if (Style.skin.motion) tween(ms) else snap()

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
    ) {
        val skin = Style.skin
        val screen = LocalDensity.current
        CompositionLocalProvider(
            LocalDensity provides Density(screen.density * skin.size / 100f, screen.fontScale * skin.text / 100f),
            // Material's own style has lines of 24 sp, whatever the size of the words.
            LocalTextStyle provides TextStyle(fontFamily = skin.letters.family, lineHeight = 1.3.em),
            content = content,
        )
    }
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
