package com.monke.tool

import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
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
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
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

private val PanelFill = Brush.linearGradient(listOf(Color(0xFF181B21), Color(0xFF101216)))
/** Fill of a normal button and of the main one. */
private val RaisedFill = Surface3
private val AccentFill = Accent

/** The surface of a card. A coloured [edge] glows, by [glow] of its strength. */
internal fun Modifier.panel(edge: Color? = null, glow: Float = 1f): Modifier {
    val shape = RoundedCornerShape(RADIUS)
    val rings = if (edge == null || glow <= 0f) this else drawBehind {
        // A few soft rings: far cheaper than a real blur on six cards.
        for (i in 1..4) {
            val d = i * 1.5.dp.toPx()
            drawRoundRect(
                edge.copy(alpha = 0.16f * glow / i), Offset(-d, -d), Size(size.width + 2 * d, size.height + 2 * d),
                CornerRadius(RADIUS.toPx() + d), Stroke(1.5.dp.toPx()),
            )
        }
    }
    return rings.clip(shape).background(PanelFill).border(1.dp, edge ?: Line, shape)
}

/**
 * The surface of a button: one flat shade and a hairline. Drawn in one pass
 * behind the content, so the fill can never miss an invalidation.
 */
private fun Modifier.raised(fill: Color = RaisedFill, edge: Color = Line): Modifier = drawBehind {
    val r = CornerRadius(RADIUS_SM.toPx())
    drawRoundRect(fill, cornerRadius = r)
    drawRoundRect(edge, cornerRadius = r, style = Stroke(1.dp.toPx()))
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
internal fun Mark(size: Dp) = Image(painterResource(R.mipmap.ic_launcher), null, Modifier.size(size))

@Composable
internal fun Brand(compact: Boolean = false) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Mark(if (compact) 24.dp else 26.dp)
        Spacer(Modifier.width(10.dp))
        Text("Monke Tool", color = Fg, fontSize = 18.sp, fontFamily = Display, fontWeight = FontWeight.Bold)
    }
}

/** Page title row: title + optional trailing content (wraps under on compact). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PageHeader(title: String, subtitle: String = "", trailing: @Composable () -> Unit = {}) {
    val compact = LocalWidthClass.current == WidthClass.Compact
    if (compact) {
        Column(Modifier.fillMaxWidth()) {
            Text(title, color = Fg, fontSize = TITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
            if (subtitle.isNotEmpty()) Text(subtitle, color = Fg3, fontSize = META)
            Spacer(Modifier.height(8.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { trailing() }
        }
    } else {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(title, color = Fg, fontSize = TITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
                if (subtitle.isNotEmpty()) Text(subtitle, color = Fg3, fontSize = META)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) { trailing() }
        }
    }
}

@Composable
internal fun Card(modifier: Modifier = Modifier, padding: Dp = 14.dp, content: @Composable () -> Unit) {
    Box(
        modifier
            .panel()
            .padding(padding),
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
        Text(title, color = Fg, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
        if (subtitle.isNotEmpty()) {
            Spacer(Modifier.width(8.dp))
            Text(subtitle, color = Fg3, fontSize = META)
        }
    }
}

@Composable
internal fun Divider() {
    Box(Modifier.fillMaxWidth().height(1.dp).background(Line))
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

/** Big call-to-action (Start / Stop monitoring). */
@Composable
internal fun PrimaryButton(
    text: String,
    icon: Ico,
    danger: Boolean,
    busy: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val fg = if (danger) Err else OnAccent
    Row(
        modifier
            .heightIn(min = 38.dp)
            .raised(if (danger) Err.copy(alpha = 0.15f) else AccentFill, if (danger) Err.copy(alpha = 0.35f) else Accent)
            .clickable(enabled = !busy, role = Role.Button) { onClick() }
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (busy) Spinner(fg) else Icon(icon, fg, 16.dp)
        Spacer(Modifier.width(8.dp))
        FitText(text, fg, BODY, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
internal fun GhostButton(
    text: String,
    icon: Ico? = null,
    color: Color = Fg,
    busy: Boolean = false,
    enabled: Boolean = true,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Row(
        modifier
            .heightIn(min = 36.dp)
            .raised()
            .clickable(enabled = enabled && !busy, role = Role.Button) { onClick() }
            .alpha(if (enabled) 1f else 0.45f)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (busy) {
            Spinner(color)
            Spacer(Modifier.width(7.dp))
        } else if (icon != null) {
            Icon(icon, color, 15.dp)
            Spacer(Modifier.width(7.dp))
        }
        FitText(text, color, BODY, fontWeight = FontWeight.Medium)
    }
}

/**
 * One of a group of buttons; the word always shows. [start]: icons and words
 * line up at the left. [main]: the page's one yellow action.
 */
@Composable
internal fun GroupButton(
    text: String, icon: Ico, fontSize: TextUnit, modifier: Modifier,
    color: Color = Fg, enabled: Boolean = true, busy: Boolean = false,
    start: Boolean = false, main: Boolean = false, onClick: () -> Unit,
) {
    val fg = if (main) OnAccent else color
    Row(
        modifier.raised(if (main) AccentFill else RaisedFill, if (main) Accent else Line)
            .clickable(enabled = enabled && !busy, role = Role.Button, onClick = onClick)
            .alpha(if (enabled) 1f else 0.38f).padding(horizontal = if (start) 10.dp else 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = if (start) Arrangement.Start else Arrangement.Center,
    ) {
        val size = if (fontSize == MICRO) 13.dp else 15.dp
        if (busy) Spinner(fg, size) else Icon(icon, fg, size)
        Spacer(Modifier.width(if (start) 9.dp else 6.dp))
        FitText(text, fg, fontSize, fontWeight = FontWeight.SemiBold)
    }
}

/** A square button with only an icon; [label] is read out. */
@Composable
internal fun IconAction(icon: Ico, label: String, color: Color = Fg, enabled: Boolean = true, back: Color = Color.Transparent, onClick: () -> Unit) {
    Box(
        Modifier.size(32.dp).clip(RoundedCornerShape(RADIUS_SM))
            .background(back)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label }
            .alpha(if (enabled) 1f else 0.4f),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, color, 15.dp) }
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
    val track by animateColorAsState(if (on) Accent else Surface4, label = "track")
    val thumb by animateColorAsState(if (on) OnAccent else Fg2, label = "thumb")
    val bias by animateFloatAsState(if (on) 1f else -1f, label = "bias")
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
            .clip(RoundedCornerShape(RADIUS))
            .background(color.copy(alpha = 0.08f))
            .border(1.dp, color.copy(alpha = 0.35f), RoundedCornerShape(RADIUS))
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Ico.Alert, color, 18.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = color, fontSize = BODY, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.height(2.dp))
            Text(body, color = Fg2, fontSize = META)
            if (compact && action != null) {
                Spacer(Modifier.height(10.dp))
                GhostButton(action, color = color, onClick = onAction)
            }
        }
        if (!compact && action != null) {
            Spacer(Modifier.width(12.dp))
            GhostButton(action, color = color, onClick = onAction)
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
            Text(label, color = Fg, fontSize = BODY)
            if (description.isNotEmpty()) Text(description, color = Fg3, fontSize = MICRO)
            Spacer(Modifier.height(8.dp))
            control()
        }
    } else {
        Row(base, verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(label, color = Fg, fontSize = BODY)
                if (description.isNotEmpty()) Text(description, color = Fg3, fontSize = MICRO)
            }
            Spacer(Modifier.width(14.dp))
            control()
        }
    }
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
            .background(Ground, RoundedCornerShape(8.dp))
            .border(1.dp, LineStrong, RoundedCornerShape(8.dp))
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BasicTextField(
            value = value,
            onValueChange = { v -> onChange(if (number) v.filter { it.isDigit() } else v) },
            singleLine = true,
            textStyle = TextStyle(color = Fg, fontSize = BODY),
            cursorBrush = SolidColor(Accent),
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

