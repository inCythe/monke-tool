package com.monke.tool

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/** Draws [face] behind everything else. */
internal fun Modifier.face(face: Face, radius: Dp): Modifier = if (face.from.alpha == 0f) this else drawWithCache {
    val r = radius.toPx().coerceAtMost(size.minDimension / 2)
    val fill = when {
        face.from == face.to -> SolidColor(face.from)
        face.across -> Brush.horizontalGradient(listOf(face.from, face.to))
        else -> Brush.verticalGradient(0f to face.from, face.end to face.to)
    }
    val line = 1.dp.toPx()
    val low = Color.White.copy(alpha = face.light * 0.4f)
    val rim = Brush.verticalGradient(0f to Color.White.copy(alpha = face.light), (14.dp.toPx() / size.height.coerceAtLeast(1f)).coerceAtMost(0.5f) to low, 1f to low)
    onDrawBehind {
        drawRoundRect(fill, cornerRadius = CornerRadius(r))
        if (face.light > 0f) drawRoundRect(
            rim, Offset(line / 2, line / 2), Size(size.width - line, size.height - line), CornerRadius((r - line / 2).coerceAtLeast(0f)), style = Stroke(line),
        )
    }
}

/** The surface of a panel. */
internal fun Modifier.panel(radius: Dp = RADIUS): Modifier = clip(RoundedCornerShape(radius)).face(PanelFace, radius)

/** A light in the colour of a client's state: along the edge, strongest at the top, and a hint of it below that. */
internal fun Modifier.glow(color: Color, radius: Dp): Modifier = drawWithCache {
    val line = 1.5.dp.toPx()
    val r = radius.toPx().coerceAtMost(size.minDimension / 2)
    val strength = Style.skin.glow / 100f
    val color = color.copy(alpha = color.alpha * strength)
    val edge = Brush.verticalGradient(0f to color, 0.45f to color.copy(alpha = 0.45f * strength), 1f to color.copy(alpha = 0.22f * strength))
    val wide = (size.width * 0.9f).coerceAtLeast(1f)
    val top = Offset(size.width / 2, 0f)
    val tint = Brush.radialGradient(listOf(color.copy(alpha = 0.22f * strength), color.copy(alpha = 0f)), top, wide)
    val flat = 46.dp.toPx() / wide
    onDrawWithContent {
        drawContent()
        withTransform({ scale(1f, flat, top) }) { drawCircle(tint, wide, top) }
        drawRoundRect(edge, Offset(line / 2, line / 2), Size(size.width - line, size.height - line), CornerRadius((r - line / 2).coerceAtLeast(0f)), style = Stroke(line))
    }
}

/**
 * Something to press: it answers in the same frame, a little smaller and lighter, whatever the
 * press has to wait for.
 */
internal fun Modifier.press(
    face: Face, radius: Dp = RADIUS_SM, enabled: Boolean = true, role: Role? = Role.Button, label: String? = null, onClick: () -> Unit,
): Modifier = (if (label != null) semantics { contentDescription = label } else this)
    .clickable(null, PressLook(radius, Style.skin.motion), enabled, role = role, onClick = onClick).face(face, radius)

/** The same in one colour, which may be transparent. */
internal fun Modifier.press(
    fill: Color, radius: Dp = RADIUS_SM, enabled: Boolean = true, role: Role? = Role.Button, label: String? = null, onClick: () -> Unit,
): Modifier = press(Face(fill), radius, enabled, role, label, onClick)

/** How a press looks. Nothing of it exists until the first press, so buttons cost little to make. */
private data class PressLook(val radius: Dp, val moves: Boolean) : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = PressNode(interactionSource, radius, moves)
}

private class PressNode(private val touches: InteractionSource, private val radius: Dp, private val moves: Boolean) : Modifier.Node(), DrawModifierNode {
    private val down = Animatable(0f)

    override fun onAttach() {
        coroutineScope.launch {
            var fingers = 0
            touches.interactions.collectLatest {
                when (it) {
                    is PressInteraction.Press -> fingers++
                    is PressInteraction.Release, is PressInteraction.Cancel -> fingers--
                }
                down.animateTo(if (fingers > 0) 1f else 0f, if (moves) tween(80) else snap())
            }
        }
    }

    override fun ContentDrawScope.draw() {
        val d = down.value
        if (d == 0f) return drawContent()
        withTransform({ if (moves) scale(1f - 0.03f * d, 1f - 0.03f * d) }) {
            this@draw.drawContent()
            drawRoundRect(Color.White.copy(alpha = 0.09f * d), cornerRadius = CornerRadius(radius.toPx().coerceAtMost(size.minDimension / 2)))
        }
    }
}

/** Makes what is too wide smaller instead of cutting it off. */
private fun Modifier.shrinkToFit() = layout { child, room ->
    val c = child.measure(room.copy(minWidth = 0, maxWidth = Constraints.Infinity))
    val fits = !room.hasBoundedWidth || c.width <= room.maxWidth
    val scale = if (fits) 1f else room.maxWidth / c.width.toFloat()
    layout((c.width * scale).roundToInt().coerceIn(room.minWidth, room.maxWidth), c.height) {
        if (fits) c.place(0, 0) else c.placeWithLayer(0, 0) {
            scaleX = scale
            scaleY = scale
            transformOrigin = TransformOrigin(0f, 0.5f)
        }
    }
}

/** Words on a picture stay readable with it. */
internal val SHADOW = Shadow(Color.Black.copy(alpha = 0.8f), Offset(0f, 1.5f), 5f)

/** One line that is always readable to its end: it shrinks when space is short. */
@Composable
internal fun FitText(
    text: String, color: Color, fontSize: TextUnit, modifier: Modifier = Modifier,
    fontWeight: FontWeight? = null, fontFamily: FontFamily? = null, lineHeight: TextUnit = TextUnit.Unspecified, shadow: Shadow? = null,
) {
    BasicText(
        text, modifier.shrinkToFit(),
        LocalTextStyle.current.merge(TextStyle(color = color, fontSize = fontSize, fontWeight = fontWeight, fontFamily = fontFamily, lineHeight = lineHeight, shadow = shadow)),
        softWrap = false, maxLines = 1,
    )
}

/** Page title row: title + optional trailing content (wraps under on compact). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PageHeader(title: String, subtitle: String = "", color: Color = Fg3, trailing: @Composable () -> Unit = {}) {
    val wc = LocalWidthClass.current
    if (wc == WidthClass.Compact) {
        Column(Modifier.fillMaxWidth()) {
            FitText(title, Fg, PAGE, fontWeight = FontWeight.Bold)
            if (subtitle.isNotEmpty()) Text(subtitle, color = color, fontSize = META)
            Spacer(Modifier.height(8.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { trailing() }
        }
    } else {
        Row(Modifier.fillMaxWidth().heightIn(min = 34.dp), verticalAlignment = Alignment.CenterVertically) {
            TitleLine(title, subtitle, Modifier.weight(1f).padding(end = 12.dp), color)
            Row(horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) { trailing() }
        }
    }
}

/** A page's title with what else to know beside it, or below it where that has no room. */
@Composable
internal fun TitleLine(title: String, subtitle: String, modifier: Modifier, color: Color = Fg3) {
    if (LocalWidthClass.current == WidthClass.Expanded) {
        Row(modifier, verticalAlignment = Alignment.CenterVertically) {
            FitText(title, Fg, PAGE, fontWeight = FontWeight.Bold)
            Spacer(Modifier.width(11.dp))
            Text(subtitle, Modifier.weight(1f).padding(top = 4.dp), color = color, fontSize = META, lineHeight = 15.sp, maxLines = 2)
        }
    } else {
        Column(modifier) {
            FitText(title, Fg, PAGE, fontWeight = FontWeight.Bold, lineHeight = 26.sp)
            if (subtitle.isNotEmpty()) Text(subtitle, color = color, fontSize = META, lineHeight = 15.sp)
        }
    }
}

@Composable
internal fun Card(modifier: Modifier = Modifier, padding: Dp = 16.dp, content: @Composable () -> Unit) {
    Box(
        modifier.panel().padding(padding),
    ) {
        Column { content() }
    }
}

/** A card that holds tight, divider-separated rows instead of padded blocks. */
@Composable
internal fun ListCard(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Card(modifier.fillMaxWidth(), padding = 0.dp) { content() }
}

@Composable
internal fun Section(title: String, subtitle: String = "") {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(title, color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.Bold)
        if (subtitle.isNotEmpty()) {
            Spacer(Modifier.width(8.dp))
            Text(subtitle, color = Fg3, fontSize = META)
        }
    }
}

@Composable
internal fun Divider() {
    Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp).height(1.dp).background(Hair))
}

@Composable
internal fun Dot(color: Color, size: Dp = 7.dp) {
    Box(Modifier.size(size).background(color, CircleShape))
}

/** Coloured dot + plain text. The text only takes a colour for a problem. */
@Composable
internal fun StateLabel(text: String, dot: Color, textColor: Color = Fg, modifier: Modifier = Modifier) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        Dot(dot, 8.dp)
        Spacer(Modifier.width(7.dp))
        FitText(text, textColor, META)
    }
}

@Composable
internal fun Spinner(color: Color, size: Dp = 14.dp) {
    val angle = remember { mutableFloatStateOf(0f) }
    // A frame-clock status indicator still moves when system animation scale is zero.
    LaunchedEffect(Unit) {
        var origin = 0L
        while (true) {
            withFrameNanos { now ->
                if (origin == 0L) origin = now
                angle.floatValue = ((now - origin) % 900_000_000L) / 900_000_000f * 360f
            }
            delay(32)
        }
    }
    Canvas(Modifier.requiredSize(size).semantics { progressBarRangeInfo = ProgressBarRangeInfo.Indeterminate }) {
        val stroke = 2.dp.toPx()
        val inset = stroke / 2
        val area = Size(this.size.width - stroke, this.size.height - stroke)
        drawArc(color.copy(alpha = color.alpha * 0.18f), 0f, 360f, false, Offset(inset, inset), area, style = Stroke(stroke))
        drawArc(color, angle.floatValue, 240f, false, Offset(inset, inset), area, style = Stroke(stroke, cap = StrokeCap.Round))
    }
}

/** The one main action of a page: Start, Build. [danger]: Stop. */
@Composable
internal fun PrimaryButton(
    text: String, icon: Ico, danger: Boolean, busy: Boolean, modifier: Modifier = Modifier, enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val fg = if (danger) Err else OnAccent
    Row(
        modifier.heightIn(min = 34.dp).alpha(if (enabled) 1f else 0.38f)
            .press(if (danger) Face(ErrBack, light = 0.14f) else MainFace, enabled = enabled && !busy, onClick = onClick)
            .padding(horizontal = 15.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center,
    ) {
        if (busy) Spinner(fg) else Icon(icon, fg, 15.dp)
        Spacer(Modifier.width(7.dp))
        FitText(text, fg, BODY, fontWeight = FontWeight.Bold)
    }
}

/** An ordinary button. [quiet]: without a surface until it is pressed. */
@Composable
internal fun GhostButton(
    text: String, icon: Ico? = null, color: Color = Fg, busy: Boolean = false, enabled: Boolean = true,
    modifier: Modifier = Modifier, quiet: Boolean = false, onClick: () -> Unit,
) {
    Row(
        modifier.heightIn(min = 34.dp).alpha(if (enabled) 1f else 0.38f)
            .press(if (quiet) Face(Color.Transparent) else ButtonFace, enabled = enabled && !busy, onClick = onClick)
            .padding(horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center,
    ) {
        if (busy || icon != null) {
            if (busy) Spinner(color) else if (icon != null) Icon(icon, color, 15.dp)
            Spacer(Modifier.width(7.dp))
        }
        FitText(text, color, BODY, fontWeight = FontWeight.SemiBold)
    }
}

/**
 * One of a group of buttons; the word always shows, the caller gives the height. [start]: icons
 * and words line up at the left. [main]: the one main action of its card.
 */
@Composable
internal fun GroupButton(
    text: String, icon: Ico, fontSize: TextUnit, modifier: Modifier,
    color: Color = Fg, enabled: Boolean = true, busy: Boolean = false,
    start: Boolean = false, main: Boolean = false, face: Face = ButtonFace, words: CardWords = CardWords.Both, onClick: () -> Unit,
) {
    val fg = if (main) OnAccent else color
    val small = fontSize == MICRO
    Row(
        modifier.alpha(if (enabled) 1f else 0.38f)
            .press(if (main) MainFace else face, enabled = enabled && !busy, label = text.takeIf { words == CardWords.Icons }, onClick = onClick)
            .padding(horizontal = if (words == CardWords.Icons) 2.dp else if (start) (if (small) 10.dp else 14.dp) else 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = if (start) Arrangement.Start else Arrangement.Center,
    ) {
        val size = if (small) 13.dp else 15.dp
        val pictured = busy || words != CardWords.Words
        if (busy) Spinner(fg, size) else if (pictured) Icon(icon, fg, size)
        if (words == CardWords.Icons) return@Row
        if (pictured) Spacer(Modifier.width(if (start) 8.dp else if (small) 5.dp else 7.dp))
        FitText(text, fg, fontSize, fontWeight = FontWeight.SemiBold)
    }
}

/** A square button with only an icon; [label] is read out. */
@Composable
internal fun IconAction(icon: Ico, label: String, color: Color = Fg, enabled: Boolean = true, back: Face = Face(Color.Transparent), onClick: () -> Unit) {
    Box(
        Modifier.size(34.dp).alpha(if (enabled) 1f else 0.38f).press(back, enabled = enabled, label = label, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, color, 16.dp) }
}

/** Two or more equal choices in one bar; the chosen one is lit. Wraps when it has no room. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun <T> Segments(options: List<Pair<T, String>>, current: T, modifier: Modifier = Modifier, enabled: Boolean = true, onPick: (T) -> Unit) {
    FlowRow(modifier.background(Night.copy(alpha = 0.55f), RoundedCornerShape(RADIUS_SM)).padding(3.dp).alpha(if (enabled) 1f else 0.38f)) {
        options.forEach { (value, text) ->
            val on = value == current
            Box(
                Modifier.height(28.dp).semantics { selected = on }
                    .press(if (on) MainFace else Face(Color.Transparent), enabled = enabled, role = Role.RadioButton) { onPick(value) }
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.Center,
            ) { FitText(text, if (on) OnAccent else Fg2, META, fontWeight = FontWeight.SemiBold) }
        }
    }
}

/** A row of the list on the left of a two-pane page; [on] is the one shown on the right. */
@Composable
internal fun PaneRow(
    text: String, on: Boolean, modifier: Modifier = Modifier, icon: Ico? = null,
    second: String = "", secondColor: Color = Fg3, onClick: () -> Unit,
) {
    Row(
        modifier.heightIn(min = if (second.isEmpty()) 36.dp else 44.dp).semantics { selected = on }
            .press(if (on) Chosen else Color.Transparent, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, if (on) AccentSoft else Fg3, 16.dp)
            Spacer(Modifier.width(10.dp))
        } else if (on) {
            Dot(AccentSoft)
            Spacer(Modifier.width(9.dp))
        }
        Column {
            FitText(text, if (on) Fg else Fg2, BODY, fontWeight = FontWeight.SemiBold)
            if (second.isNotEmpty()) FitText(second, secondColor, MICRO)
        }
    }
}

/**
 * A list and what is chosen in it: side by side, each scrolling on its own, or on a narrow screen
 * the list as a wrapping row above the content. Another [shown] starts at its top, and only its
 * side is made anew. [framed]: the content is one panel.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun TwoPanes(listWidth: Dp, list: @Composable () -> Unit, shown: Any? = null, framed: Boolean = false, content: @Composable () -> Unit) {
    if (LocalWidthClass.current == WidthClass.Compact) {
        val scroll = rememberScrollState()
        LaunchedEffect(shown) { scroll.scrollTo(0) }
        Column(Modifier.fillMaxSize().verticalScroll(scroll).padding(bottom = 12.dp)) {
            FlowRow(Modifier.fillMaxWidth().panel().padding(8.dp), Arrangement.spacedBy(4.dp), Arrangement.spacedBy(4.dp)) { list() }
            Spacer(Modifier.height(10.dp))
            key(shown) { Column(if (framed) Modifier.fillMaxWidth().panel().padding(vertical = 4.dp) else Modifier) { content() } }
        }
    } else {
        Row(Modifier.fillMaxSize().padding(bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Column(
                Modifier.width(listWidth).fillMaxHeight().panel().verticalScroll(rememberScrollState()).padding(9.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) { list() }
            key(shown) {
                Column(Modifier.weight(1f).fillMaxHeight().then(if (framed) Modifier.panel() else Modifier).verticalScroll(rememberScrollState()).padding(vertical = if (framed) 4.dp else 0.dp)) { content() }
            }
        }
    }
}

/**
 * How many of [total] parts of a long page to make now: those in sight first, the rest over the
 * next frames, so that the page is there at once.
 */
@Composable
internal fun partsSoFar(total: Int, first: Int = 6, step: Int = 2): Int {
    var n by remember { mutableIntStateOf(first) }
    LaunchedEffect(total) {
        while (n < total) {
            withFrameNanos { }
            n += step
        }
    }
    return minOf(n, total)
}

/** Two-tap confirmation: the first tap arms the button for 3 s. */
@Composable
internal fun rememberConfirm(): Pair<String?, (String) -> Boolean> {
    var armed by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(armed) {
        if (armed != null) {
            delay(3_000)
            armed = null
        }
    }
    return armed to { key: String ->
        if (armed == key) {
            armed = null
            true
        } else {
            armed = key
            false
        }
    }
}

@Composable
internal fun Switch(on: Boolean) {
    val at = animateFloatAsState(if (on) 1f else 0f, moving(150), label = "switch")
    // Only drawn anew while it moves.
    Canvas(Modifier.size(42.dp, 24.dp)) {
        val t = at.value
        val r = CornerRadius(size.height / 2)
        drawRoundRect(Track, cornerRadius = r)
        if (t > 0f) drawRoundRect(Brush.horizontalGradient(listOf(Accent, AccentDeep)), cornerRadius = r, alpha = t)
        drawCircle(lerp(Fg3, OnAccent, t), 9.dp.toPx(), Offset(size.height / 2 + (size.width - size.height) * t, size.height / 2))
    }
}

@Composable
internal fun Banner(
    color: Color,
    title: String,
    body: String,
    action: String? = null,
    modifier: Modifier = Modifier,
    onAction: () -> Unit = {},
) {
    val compact = LocalWidthClass.current == WidthClass.Compact
    Row(
        modifier
            .fillMaxWidth()
            .panel()
            .padding(horizontal = 14.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Ico.Alert, color, 18.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = Fg, fontSize = BODY, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(2.dp))
            Text(body, color = Fg2, fontSize = META)
            if (compact && action != null) {
                Spacer(Modifier.height(10.dp))
                GhostButton(action, onClick = onAction)
            }
        }
        if (!compact && action != null) {
            Spacer(Modifier.width(12.dp))
            GhostButton(action, onClick = onAction)
        }
    }
}

/**
 * Lays children out in `columns` equal-width columns, row by row. Used for
 * KPI tiles, settings cards and field groups so they reflow with the width.
 */
@Composable
internal fun Grid(
    columns: Int,
    items: List<@Composable (Modifier) -> Unit>,
    spacing: Dp = 12.dp,
) {
    val cols = columns.coerceAtLeast(1)
    Column(verticalArrangement = Arrangement.spacedBy(spacing)) {
        items.chunked(cols).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(spacing)) {
                row.forEach { item -> item(Modifier.weight(1f)) }
                repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

/**
 * One settings line: label + description on the left, a control on the
 * right. `stack` puts a wide control under the text; `checked` makes the whole
 * line a switch.
 */
@Composable
internal fun SettingRow(
    label: String,
    description: String = "",
    stack: Boolean = false,
    checked: Boolean? = null,
    onChange: (Boolean) -> Unit = {},
    control: @Composable () -> Unit,
) {
    val base = Modifier.fillMaxWidth().let { m ->
        if (checked != null) m.toggleable(checked, role = Role.Switch, onValueChange = onChange) else m
    }.padding(horizontal = 16.dp, vertical = 10.dp)
    if (stack) {
        Column(base) {
            Text(label, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold)
            if (description.isNotEmpty()) Text(description, color = Fg3, fontSize = META)
            Spacer(Modifier.height(8.dp))
            control()
        }
    } else {
        Row(base, verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(label, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold)
                if (description.isNotEmpty()) Text(description, color = Fg3, fontSize = META)
            }
            Spacer(Modifier.width(14.dp))
            control()
        }
    }
}

/**
 * A value to slide to. [track] paints the bar instead of the accent. [onChange] comes while the
 * finger moves, only when the value is another one.
 */
@Composable
internal fun Slide(
    value: Int, range: IntRange, label: String, step: Int = 1, track: List<Color>? = null,
    modifier: Modifier = Modifier.width(240.dp), onChange: (Int) -> Unit,
) {
    val now by rememberUpdatedState(value)
    val change by rememberUpdatedState(onChange)
    fun at(x: Float, width: Float, edge: Float): Int {
        val part = ((x - edge) / (width - 2 * edge)).coerceIn(0f, 1f)
        return (range.first + (part * (range.last - range.first) / step).roundToInt() * step).coerceIn(range)
    }
    Box(
        modifier.height(34.dp).semantics {
            contentDescription = label
            progressBarRangeInfo = ProgressBarRangeInfo(value.toFloat(), range.first.toFloat()..range.last.toFloat())
            setProgress { change(it.roundToInt().coerceIn(range)); true }
        }.pointerInput(range, step) {
            val edge = 9.dp.toPx()
            detectTapGestures { p -> at(p.x, size.width.toFloat(), edge).let { if (it != now) change(it) } }
        }.pointerInput(range, step) {
            val edge = 9.dp.toPx()
            detectHorizontalDragGestures { c, _ ->
                c.consume()
                at(c.position.x, size.width.toFloat(), edge).let { if (it != now) change(it) }
            }
        }.drawBehind {
            val edge = 9.dp.toPx()
            val high = (if (track == null) 5.dp else 12.dp).toPx()
            val x = edge + (size.width - 2 * edge) * (value - range.first) / (range.last - range.first)
            val from = Offset(edge - high / 2, (size.height - high) / 2)
            val bar = Size(size.width - 2 * edge + high, high)
            val r = CornerRadius(high / 2)
            if (track != null) drawRoundRect(Brush.horizontalGradient(track, edge, size.width - edge), from, bar, r)
            else {
                drawRoundRect(Track, from, bar, r)
                drawRoundRect(Accent, from, bar.copy(width = x - from.x), r)
            }
            drawCircle(Color.Black.copy(alpha = 0.35f), edge, Offset(x, size.height / 2))
            drawCircle(Color.White, edge - 1.5.dp.toPx(), Offset(x, size.height / 2))
        },
    )
}

/** Small inline text box for a settings row; `number` keeps only digits. */
@Composable
internal fun InlineField(
    value: String,
    hint: String,
    number: Boolean = true,
    suffix: String = "",
    modifier: Modifier = Modifier.width(110.dp),
    secret: Boolean = false,
    enabled: Boolean = true,
    onDone: (() -> Unit)? = null,
    onChange: (String) -> Unit,
) {
    Row(
        modifier
            .heightIn(min = 34.dp)
            .face(ButtonFace, RADIUS_SM)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BasicTextField(
            value = value,
            enabled = enabled,
            onValueChange = { v -> onChange(if (number) v.filter { it.isDigit() } else v) },
            singleLine = true,
            textStyle = LocalTextStyle.current.merge(TextStyle(color = Fg, fontSize = BODY)),
            cursorBrush = SolidColor(AccentSoft),
            keyboardOptions = KeyboardOptions(
                keyboardType = if (secret) KeyboardType.Password else if (number) KeyboardType.Number else KeyboardType.Text,
                imeAction = if (onDone != null) ImeAction.Done else ImeAction.Default,
            ),
            keyboardActions = KeyboardActions(onDone = onDone?.let { { it() } }),
            visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
            modifier = Modifier.weight(1f),
            decorationBox = { inner ->
                if (value.isEmpty()) FitText(hint, Fg3, BODY)
                inner()
            },
        )
        if (suffix.isNotEmpty()) {
            Spacer(Modifier.width(6.dp))
            Text(suffix, color = Fg3, fontSize = MICRO, maxLines = 1)
        }
    }
}

