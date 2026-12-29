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
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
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

// ---- Design tokens (described in DESIGN.md) --------------------------

/** What a surface looks like: a fall of two colours and a thin light along its edge, strongest at the top. */
@Immutable
internal data class Face(
    val from: Color, val to: Color = from,
    /** From left to right instead of top to bottom. */
    val across: Boolean = false,
    /** How strong the light is at the top edge. */
    val light: Float = 0f,
    /** Where [to] is reached. */
    val end: Float = 1f,
)

/**
 * The colour of everything that is not an accent. All grounds have the lightness of the first one,
 * so words are as readable on each of them.
 */
internal enum class Ground(val key: String, val label: String, private val hue: Float, private val strength: Float, private val light: Float = 1f) {
    Plum("plum", "Plum", 278f, 1f),
    Night("night", "Night", 248f, 1.35f),
    Ocean("ocean", "Ocean", 212f, 1.5f),
    Jungle("jungle", "Jungle", 155f, 1.1f),
    Ember("ember", "Ember", 16f, 1.1f),
    Berry("berry", "Berry", 322f, 1.2f),
    Graphite("graphite", "Graphite", 220f, 0.3f),
    Black("black", "Black", 240f, 0.2f, 0.65f);

    /** A shade of this ground: [s] and [l] are saturation and lightness in the first one. */
    fun shade(s: Float, l: Float) = Color.hsl(hue, (s * strength).coerceAtMost(1f), l * light)
    private fun ink(s: Float, l: Float) = Color.hsl(hue, (s * strength).coerceAtMost(1f), l)

    val night = if (light < 1f) Color.Black else shade(0.33f, 0.094f)
    /** A panel in one colour. */
    val chrome = shade(0.3f, 0.16f)
    val raised = shade(0.25f, 0.225f)
    /** Under a meter, a slider or a switch that is off. */
    val track = shade(0.23f, 0.284f)
    /** What is chosen in a list. */
    val chosen = shade(0.23f, 0.25f)
    /** The large logo behind the pages. */
    val art = shade(0.32f, 0.133f)
    val second = ink(0.18f, 0.8f)
    val third = ink(0.16f, 0.7f)

    val panelTop = shade(0.27f, 0.194f)
    val panelEnd = shade(0.31f, 0.147f)
    val button = Face(shade(0.23f, 0.278f), shade(0.26f, 0.218f), light = 0.14f)
    /** A button on a picture. */
    val glass = Face(shade(0.24f, 0.31f).copy(alpha = 0.85f), shade(0.26f, 0.235f).copy(alpha = 0.9f), light = 0.14f)
    /** A card without a picture. */
    val card = Face(shade(0.28f, 0.165f), shade(0.36f, 0.104f))
    /** The dark over a picture, behind words and buttons. */
    val fade = shade(0.36f, if (light < 1f) 0.09f else 0.104f)
}

/** An accent the person can choose. The same [key] is the same accent. */
internal class AccentColor(val key: String, val label: String, val main: Color, val on: Color = Color.White) {
    // A light accent needs less of everything, or white words on it are lost.
    val light = on != Color.White
    val deep = if (key == "mango") Color(0xFFFF8A3A) else lerp(main, Color.Black, if (light) 0.12f else 0.3f)
    val soft = when (key) {
        "mango" -> Color(0xFFFFB53A)
        "violet" -> Color(0xFFA9A9FF)
        else -> lerp(main, Color.White, if (light) 0.2f else 0.5f)
    }
    /** The main button and whatever else is switched on. */
    val face = Face(main, deep, across = true, light = if (light) 0.5f else 0.3f)

    override fun equals(other: Any?) = other is AccentColor && other.key == key
    override fun hashCode() = key.hashCode()

    companion object {
        val Mango = AccentColor("mango", "Mango", Color(0xFFFFC93C), Color(0xFF2A1200))
        val Violet = AccentColor("violet", "Violet", Color(0xFF6B4BFF))
        val Blue = AccentColor("blue", "Blue", Color(0xFF2466F0))
        val Teal = AccentColor("teal", "Teal", Color(0xFF0B7F78))
        val Green = AccentColor("green", "Green", Color(0xFF1B7F45))
        val Orange = AccentColor("orange", "Orange", Color(0xFFBD4F16))
        val Red = AccentColor("red", "Red", Color(0xFFD22F3D))
        val Pink = AccentColor("pink", "Pink", Color(0xFFCF2E78))
        val Banana = AccentColor("banana", "Banana", Color(0xFFF2C744), Color(0xFF1D1804))
        val entries = listOf(Mango, Violet, Blue, Teal, Green, Orange, Red, Pink, Banana)

        /** Any colour of the rainbow, as light as it can be with white words on it. */
        fun ofHue(hue: Int): AccentColor {
            val h = hue.coerceIn(0, 359)
            var l = 0.66f
            while (l > 0.2f && 1.05f / (Color.hsl(h.toFloat(), 0.72f, l).luminance() + 0.05f) < 4.6f) l -= 0.01f
            return AccentColor("hue:$h", "Own", Color.hsl(h.toFloat(), 0.72f, l))
        }

        fun of(key: String): AccentColor =
            entries.find { it.key == key } ?: key.removePrefix("hue:").takeIf { it != key }?.toIntOrNull()?.let(::ofHue) ?: Mango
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

/** Where a card has its buttons. */
internal enum class CardButtons(val key: String, val label: String) { Bottom("bottom", "Bottom"), Left("left", "Left"), Right("right", "Right") }

/** What the buttons of a card show. */
internal enum class CardWords(val key: String, val label: String) { Both("both", "Icon and word"), Words("words", "Word"), Icons("icons", "Icon") }

/** How buttons are drawn. */
internal enum class ButtonLook(val key: String, val label: String) {
    Glossy("glossy", "Glossy"), Flat("flat", "Flat"), Outline("outline", "Outline");

    fun of(f: Face): Face = when (this) {
        Glossy -> f
        Flat -> f.copy(from = lerp(f.from, f.to, 0.5f), to = lerp(f.from, f.to, 0.5f), light = 0f)
        Outline -> f.copy(from = f.to.copy(alpha = f.to.alpha * 0.45f), to = f.to.copy(alpha = f.to.alpha * 0.45f), light = 0.5f)
    }
}

/** The colours that say how a client is. All are readable as words on every ground. */
internal enum class StateColors(val key: String, val label: String, val ok: Color, val move: Color, val warn: Color, val bad: Color) {
    Normal("normal", "Normal", Color(0xFF45D483), Color(0xFF7CC4FF), Color(0xFFFFB35C), Color(0xFFFF8D95)),
    Vivid("vivid", "Vivid", Color(0xFF1FE87A), Color(0xFF4DB5FF), Color(0xFFFFA51F), Color(0xFFFF6B78)),
    Soft("soft", "Soft", Color(0xFF9AD6B0), Color(0xFFADCBE8), Color(0xFFE6C79A), Color(0xFFEBABB0)),
    /** No red against green. */
    Safe("safe", "Colour-blind", Color(0xFF5CB8FF), Color(0xFFD2B4FF), Color(0xFFF7DC4A), Color(0xFFFF9447)),
}

/** Everything the person can choose about the look. The defaults are Monke's own look. */
internal data class Skin(
    val accent: AccentColor = AccentColor.Mango,
    val backdrop: Backdrop = Backdrop.Logo,
    val ground: Ground = Ground.Plum,
    /** Corners, in percent of the usual ones. */
    val round: Int = 100,
    /** How solid panels are, in percent. */
    val panel: Int = 100,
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
    val buttons: CardButtons = CardButtons.Bottom,
    val appNames: Boolean = true,
    /** "Account A" instead of the account's name, wherever Monke shows one. */
    val hideNames: Boolean = false,
    val meters: Boolean = true,
    val tiles: Boolean = true,
    val states: StateColors = StateColors.Normal,
    /** The light of a client's state along its card, in percent. */
    val glow: Int = 100,
    /** How dark a card's picture gets behind words and buttons, in percent. */
    val shade: Int = 100,
    /** Height of the cards, in percent of what fits best. */
    val tall: Int = 100,
    val words: CardWords = CardWords.Both,
    val look: ButtonLook = ButtonLook.Glossy,
    val time: Boolean = true,
    val fps: Boolean = true,
    /** "Executor loaded" on cards; that it is missing always shows. */
    val executor: Boolean = true,
    /** The large logo in the top bar. */
    val bigLogo: Boolean = true,
) {
    /** The part of the settings that has a key of its own in the engine is not in here. */
    fun toJson(): JSONObject = JSONObject()
        .put("ground", ground.key).put("round", round).put("panel", panel).put("dim", dim).put("picture", picture)
        .put("letters", letters.key).put("text", text).put("size", size).put("motion", motion).put("columns", columns)
        .put("trouble_first", troubleFirst).put("buttons", buttons.key)
        .put("app_names", appNames).put("hide_names", hideNames).put("meters", meters).put("tiles", tiles)
        .put("states", states.key).put("glow", glow).put("shade", shade).put("tall", tall).put("words", words.key)
        .put("button_look", look.key).put("time", time).put("fps", fps).put("executor", executor).put("big_logo", bigLogo)

    /** The whole look as text, to keep it or give it to someone. Without the own picture, which stays on this phone. */
    fun toText(): String = JSONObject()
        .put("accent", accent.key).put("background", (if (backdrop == Backdrop.Picture) Backdrop.Logo else backdrop).key)
        .put("look", toJson().apply { remove("picture"); remove("hide_names") }).toString()

    companion object {
        /** A look from [toText], or null if the text is none. The own picture and hidden names stay as they are [now]. */
        fun ofText(text: String, now: Skin): Skin? = runCatching {
            val o = JSONObject(text.trim())
            if (!o.has("look")) return null
            of(o).copy(picture = now.picture, hideNames = now.hideNames).let { if (it.backdrop == Backdrop.Picture) it.copy(backdrop = Backdrop.Logo) else it }
        }.getOrNull()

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
                buttons = CardButtons.entries.find { it.key == o.optString("buttons") } ?: if (o.optBoolean("buttons_left")) CardButtons.Left else d.buttons,
                appNames = o.optBoolean("app_names", d.appNames),
                hideNames = o.optBoolean("hide_names", d.hideNames),
                meters = o.optBoolean("meters", d.meters),
                tiles = o.optBoolean("tiles", d.tiles),
                states = StateColors.entries.find { it.key == o.optString("states") } ?: d.states,
                glow = n("glow", d.glow, 0..100),
                shade = n("shade", d.shade, 30..100),
                tall = n("tall", d.tall, 60..160),
                words = CardWords.entries.find { it.key == o.optString("words") } ?: d.words,
                look = ButtonLook.entries.find { it.key == o.optString("button_look") } ?: d.look,
                time = o.optBoolean("time", d.time),
                fps = o.optBoolean("fps", d.fps),
                executor = o.optBoolean("executor", d.executor),
                bigLogo = o.optBoolean("big_logo", d.bigLogo),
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
/** A panel or bar on the scene. */
internal val PanelFace: Face get() = Style.skin.run { Face(ground.panelTop.copy(alpha = panel / 100f), ground.panelEnd.copy(alpha = panel / 100f), light = 0.18f, end = 0.6f) }
internal val Raised: Color get() = Style.skin.ground.raised
internal val Track: Color get() = Style.skin.ground.track
/** An ordinary button. */
internal val ButtonFace: Face get() = Style.skin.run { look.of(ground.button) }
/** A button on a picture. */
internal val GlassFace: Face get() = Style.skin.run { look.of(ground.glass) }
/** The one main button. */
internal val MainFace: Face get() = Style.skin.accent.face.let { if (Style.skin.look == ButtonLook.Glossy) it else ButtonLook.Flat.of(it) }
internal val Fg = Color(0xFFFFFFFF)
internal val Fg2: Color get() = Style.skin.ground.second
internal val Fg3: Color get() = Style.skin.ground.third
/** Hairline between two rows of one panel. */
internal val Hair = Color(0x12FFFFFF)
internal val Ok: Color get() = Style.skin.states.ok
internal val Info: Color get() = Style.skin.states.move
internal val Warn: Color get() = Style.skin.states.warn
internal val Err: Color get() = Style.skin.states.bad
internal val ErrBack: Color get() = lerp(Color(0xFFC03048), Chrome, 0.7f)

internal val Accent: Color get() = Style.skin.accent.main
internal val AccentDeep: Color get() = Style.skin.accent.deep
internal val AccentSoft: Color get() = Style.skin.accent.soft
internal val OnAccent: Color get() = Style.skin.accent.on
internal val Chosen: Color get() = Style.skin.ground.chosen

private fun rounded(usual: Float): Dp = (usual * Style.skin.round / 100f).dp

/** The bars at the top, the side and the bottom: half as round as they are high. */
internal val RADIUS_BAR: Dp get() = rounded(27f)
/** Panels. Never so round that the corners cut into the words. */
internal val RADIUS: Dp get() = rounded(22f).coerceAtMost(28.dp)
/** Cards. */
internal val RADIUS_CARD: Dp get() = rounded(20f).coerceAtMost(26.dp)
/** Buttons and fields: whole pills. */
internal val RADIUS_SM: Dp get() = rounded(18f)
/** Pictures and small things. */
internal val RADIUS_XS: Dp get() = rounded(14f)

/** How something moves for [ms], or not at all if the person wants none of that. */
internal fun <T> moving(ms: Int): FiniteAnimationSpec<T> = if (Style.skin.motion) tween(ms) else snap()

internal val MICRO = 11.sp
internal val META = 12.sp
internal val BODY = 13.sp
internal val SUBTITLE = 15.sp
internal val TAB = 13.sp
internal val TITLE = 18.sp
internal val PAGE = 22.sp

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
internal enum class Tone {
    Ok, Move, Bad, Idle;

    val color: Color get() = when (this) {
        Ok -> com.monke.tool.Ok
        Move -> Info
        Bad -> Err
        Idle -> Color(0xFF9A96A8)
    }
    val word: Color get() = if (this == Idle) Color(0xFFC9C3D3) else color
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
