package com.monke.tool

import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.BiasAlignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.layout
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlin.math.roundToInt

/** The surface of a card: one shade over the scene, no line around it. */
internal fun Modifier.panel(): Modifier = clip(RoundedCornerShape(RADIUS)).background(Panel)

/**
 * Something to press: it answers in the same frame, a little smaller and lighter, whatever the
 * press has to wait for. [fill] may be transparent. [end] makes it a gradient.
 */
@Composable
internal fun Modifier.press(
    fill: Color = Raised, end: Color = fill, radius: Dp = RADIUS_SM,
    enabled: Boolean = true, role: Role? = Role.Button, label: String? = null, onClick: () -> Unit,
): Modifier {
    val touch = remember { MutableInteractionSource() }
    val down by touch.collectIsPressedAsState()
    val size = animateFloatAsState(if (down && Style.skin.motion) 0.97f else 1f, moving(80), label = "press")
    val named = if (label != null) semantics { contentDescription = label } else this
    return named.graphicsLayer {
        scaleX = size.value
        scaleY = size.value
    }.drawBehind {
        val r = CornerRadius(radius.toPx())
        if (end == fill) drawRoundRect(fill, cornerRadius = r)
        else drawRoundRect(Brush.horizontalGradient(listOf(fill, end)), cornerRadius = r)
        if (down) drawRoundRect(Color.White.copy(alpha = 0.09f), cornerRadius = r)
    }.clickable(touch, null, enabled, role = role, onClick = onClick)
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

/** One line that is always readable to its end: it shrinks when space is short. */
@Composable
internal fun FitText(
    text: String, color: Color, fontSize: TextUnit, modifier: Modifier = Modifier,
    fontWeight: FontWeight? = null, fontFamily: FontFamily? = null, lineHeight: TextUnit = TextUnit.Unspecified,
) {
    Text(
        text, color = color, fontSize = fontSize, fontWeight = fontWeight, fontFamily = fontFamily, lineHeight = lineHeight,
        maxLines = 1, softWrap = false, modifier = modifier.shrinkToFit(),
    )
}

/** Monke's own icon. */
@Composable
internal fun Mark(size: Dp) = Image(painterResource(R.drawable.logo), null, Modifier.size(size))

@Composable
internal fun Brand(compact: Boolean = false) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Mark(if (compact) 24.dp else 26.dp)
        Spacer(Modifier.width(10.dp))
        Text("Monke Tool", color = Fg, fontSize = 18.sp, fontWeight = FontWeight.Bold)
    }
}

/** Page title row: title + optional trailing content (wraps under on compact). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PageHeader(title: String, subtitle: String = "", trailing: @Composable () -> Unit = {}) {
    val compact = LocalWidthClass.current == WidthClass.Compact
    if (compact) {
        Column(Modifier.fillMaxWidth()) {
            FitText(title, Fg, PAGE, fontWeight = FontWeight.Bold)
            if (subtitle.isNotEmpty()) Text(subtitle, color = Fg3, fontSize = META)
            Spacer(Modifier.height(8.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { trailing() }
        }
    } else {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                FitText(title, Fg, PAGE, fontWeight = FontWeight.Bold)
                if (subtitle.isNotEmpty()) Text(subtitle, color = Fg3, fontSize = META)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) { trailing() }
        }
    }
}

@Composable
internal fun Card(modifier: Modifier = Modifier, padding: Dp = 14.dp, content: @Composable () -> Unit) {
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
    Box(Modifier.fillMaxWidth().height(1.dp).background(Hair))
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
    CircularProgressIndicator(modifier = Modifier.size(size), color = color, strokeWidth = 2.dp, trackColor = Color.Transparent)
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
            .press(if (danger) ErrBack else Accent, if (danger) ErrBack else AccentDeep, enabled = enabled && !busy, onClick = onClick)
            .padding(horizontal = 14.dp),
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
            .press(if (quiet) Color.Transparent else Raised, enabled = enabled && !busy, onClick = onClick)
            .padding(horizontal = 12.dp),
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
    start: Boolean = false, main: Boolean = false, onClick: () -> Unit,
) {
    val fg = if (main) OnAccent else color
    val small = fontSize == MICRO
    Row(
        modifier.alpha(if (enabled) 1f else 0.38f)
            .press(if (main) Accent else Raised, if (main) AccentDeep else Raised, if (small) RADIUS_XS else RADIUS_SM, enabled && !busy, onClick = onClick)
            .padding(horizontal = if (start) 10.dp else 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = if (start) Arrangement.Start else Arrangement.Center,
    ) {
        val size = if (small) 13.dp else 15.dp
        if (busy) Spinner(fg, size) else Icon(icon, fg, size)
        Spacer(Modifier.width(if (start) 8.dp else 6.dp))
        FitText(text, fg, fontSize, fontWeight = FontWeight.SemiBold)
    }
}

/** A square button with only an icon; [label] is read out. */
@Composable
internal fun IconAction(icon: Ico, label: String, color: Color = Fg, enabled: Boolean = true, back: Color = Color.Transparent, onClick: () -> Unit) {
    Box(
        Modifier.size(34.dp).alpha(if (enabled) 1f else 0.38f).press(back, enabled = enabled, label = label, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, color, 16.dp) }
}

/** Two or more equal choices in one bar; the chosen one is lit. Wraps when it has no room. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun <T> Segments(options: List<Pair<T, String>>, current: T, modifier: Modifier = Modifier, enabled: Boolean = true, onPick: (T) -> Unit) {
    FlowRow(modifier.background(Raised, RoundedCornerShape(RADIUS_SM)).padding(3.dp).alpha(if (enabled) 1f else 0.38f)) {
        options.forEach { (value, text) ->
            val on = value == current
            Box(
                Modifier.height(28.dp).semantics { selected = on }
                    .press(if (on) ChosenHigh else Color.Transparent, radius = RADIUS_XS, enabled = enabled, role = Role.RadioButton) { onPick(value) }
                    .padding(horizontal = 11.dp),
                contentAlignment = Alignment.Center,
            ) { FitText(text, if (on) Fg else Fg2, META, fontWeight = FontWeight.SemiBold) }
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
        modifier.heightIn(min = if (second.isEmpty()) 38.dp else 44.dp).semantics { selected = on }
            .press(if (on) Chosen else Color.Transparent, role = Role.Tab, onClick = onClick)
            .drawBehind {
                if (on) drawRoundRect(AccentSoft, Offset(0f, size.height * 0.26f), Size(3.dp.toPx(), size.height * 0.48f), CornerRadius(2.dp.toPx()))
            }
            .padding(horizontal = 12.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, if (on) AccentSoft else Fg3, 16.dp)
            Spacer(Modifier.width(10.dp))
        }
        Column {
            FitText(text, if (on) Fg else Fg2, BODY, fontWeight = FontWeight.SemiBold)
            if (second.isNotEmpty()) FitText(second, secondColor, MICRO)
        }
    }
}

/**
 * A list and what is chosen in it: side by side, each scrolling on its own, or on a narrow screen
 * the list as a wrapping row above the content.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun TwoPanes(listWidth: Dp, list: @Composable () -> Unit, content: @Composable () -> Unit) {
    if (LocalWidthClass.current == WidthClass.Compact) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 12.dp)) {
            FlowRow(Modifier.fillMaxWidth().panel().padding(6.dp), Arrangement.spacedBy(4.dp), Arrangement.spacedBy(4.dp)) { list() }
            Spacer(Modifier.height(10.dp))
            content()
        }
    } else {
        Row(Modifier.fillMaxSize().padding(bottom = 10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Column(
                Modifier.width(listWidth).fillMaxHeight().panel().verticalScroll(rememberScrollState()).padding(7.dp),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) { list() }
            Column(Modifier.weight(1f).fillMaxHeight().verticalScroll(rememberScrollState())) { content() }
        }
    }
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
    val track by animateColorAsState(if (on) Accent else Raised, moving(150), label = "track")
    val thumb by animateColorAsState(if (on) OnAccent else Fg2, moving(150), label = "thumb")
    val bias by animateFloatAsState(if (on) 1f else -1f, moving(150), label = "bias")
    Box(
        Modifier.width(40.dp).height(22.dp).background(track, RoundedCornerShape(11.dp)).padding(3.dp),
        contentAlignment = BiasAlignment(bias, 0f),
    ) {
        Box(Modifier.size(16.dp).background(thumb, CircleShape))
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
    }.padding(horizontal = 14.dp, vertical = 10.dp)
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
                drawRoundRect(Raised, from, bar, r)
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
    onChange: (String) -> Unit,
) {
    Row(
        modifier
            .heightIn(min = 34.dp)
            .background(Raised, RoundedCornerShape(RADIUS_SM))
            .padding(horizontal = 11.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BasicTextField(
            value = value,
            onValueChange = { v -> onChange(if (number) v.filter { it.isDigit() } else v) },
            singleLine = true,
            textStyle = LocalTextStyle.current.merge(TextStyle(color = Fg, fontSize = BODY)),
            cursorBrush = SolidColor(AccentSoft),
            keyboardOptions = KeyboardOptions(keyboardType = if (number) KeyboardType.Number else KeyboardType.Text),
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

