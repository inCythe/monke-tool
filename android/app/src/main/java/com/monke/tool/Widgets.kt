package com.monke.tool

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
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
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.BiasAlignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** The yellow tile that stands for Monke. */
@Composable
internal fun Mark(size: Dp) {
    Box(Modifier.size(size).background(Accent, RoundedCornerShape(size * 0.3f)), contentAlignment = Alignment.Center) {
        Text(
            "M", color = OnAccent, fontSize = (size.value * 0.58f).sp, lineHeight = (size.value * 0.7f).sp,
            fontFamily = Display, fontWeight = FontWeight.Bold,
        )
    }
}

@Composable
internal fun Brand(compact: Boolean = false) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Mark(if (compact) 24.dp else 26.dp)
        Spacer(Modifier.width(10.dp))
        Text("Monke", color = Fg, fontSize = 18.sp, fontFamily = Display, fontWeight = FontWeight.Bold)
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
            .clip(RoundedCornerShape(RADIUS))
            .background(Surface2)
            .border(1.dp, Line, RoundedCornerShape(RADIUS))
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
        Text(text, color = textColor, fontSize = META, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
    }
}

/** One segment per state, sized by how many accounts are in it. */
@Composable
internal fun StateBar(accounts: List<Acc>, running: Boolean) {
    val groups = accounts.groupBy { it.status }.map { (status, list) -> Triple(status, list.size, toneOf(status, running)) }
        .sortedWith(compareBy({ it.third.ordinal }, { -it.second }))
    Row(
        Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(4.dp))
            .semantics { contentDescription = groups.joinToString { "${it.second} ${it.first}" } },
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        groups.forEach { (_, n, tone) -> Box(Modifier.weight(n.toFloat()).fillMaxHeight().background(tone.color)) }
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
    val bg by animateColorAsState(if (danger) Surface3 else Accent, label = "primaryBg")
    val fg = if (danger) Err else OnAccent
    Row(
        modifier
            .heightIn(min = 40.dp)
            .clip(RoundedCornerShape(RADIUS_SM))
            .background(bg)
            .clickable(enabled = !busy, role = Role.Button) { onClick() }
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (busy) Spinner(fg) else Icon(icon, fg, 16.dp)
        Spacer(Modifier.width(8.dp))
        Text(text, color = fg, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1)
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
            .clip(RoundedCornerShape(RADIUS_SM))
            .background(Surface3)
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
        Text(text, color = color, fontSize = BODY, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false)
    }
}

/** Compact per-account action: icon + label, spinner while its call runs. */
@Composable
internal fun ActionChip(
    text: String,
    icon: Ico,
    color: Color = Fg2,
    busy: Boolean = false,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    Row(
        Modifier
            .heightIn(min = 30.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(Surface3)
            .clickable(enabled = enabled && !busy, role = Role.Button) { onClick() }
            .alpha(if (enabled || busy) 1f else 0.4f)
            .padding(horizontal = 7.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (busy) Spinner(color, 12.dp) else Icon(icon, color, 12.dp)
        Spacer(Modifier.width(4.dp))
        Text(text, color = color, fontSize = MICRO, letterSpacing = 0.sp, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false)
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
    onAction: () -> Unit = {},
) {
    val compact = LocalWidthClass.current == WidthClass.Compact
    Row(
        Modifier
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

/** Metric tile; `fraction` (0..1) draws a thin meter under the value. */
@Composable
internal fun Kpi(
    name: String,
    value: String,
    note: String,
    icon: Ico,
    modifier: Modifier = Modifier,
    fraction: Float? = null,
    meterColor: Color = Accent,
) {
    Card(modifier, padding = 12.dp) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, Fg3, 13.dp)
            Spacer(Modifier.width(6.dp))
            Text(name, color = Fg3, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        }
        Spacer(Modifier.height(4.dp))
        Row(verticalAlignment = Alignment.Bottom) {
            Text(value, color = Fg, fontSize = METRIC, fontFamily = Display, fontWeight = FontWeight.Bold, maxLines = 1)
            Spacer(Modifier.width(8.dp))
            Text(note, color = Fg3, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(bottom = 3.dp))
        }
        if (fraction != null) {
            val f by animateFloatAsState(fraction.coerceIn(0f, 1f), label = "meter")
            Spacer(Modifier.height(8.dp))
            Box(Modifier.fillMaxWidth().height(3.dp).background(Surface4, RoundedCornerShape(2.dp))) {
                Box(Modifier.fillMaxWidth(f).fillMaxHeight().background(meterColor, RoundedCornerShape(2.dp)))
            }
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

/** Grid whose column count follows the available width (`minItem` each). */
@Composable
internal fun AutoGrid(
    minItem: Dp,
    maxColumns: Int,
    items: List<@Composable (Modifier) -> Unit>,
    spacing: Dp = 12.dp,
) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val fit = ((maxWidth + spacing) / (minItem + spacing)).toInt()
        Grid(fit.coerceIn(1, maxColumns), items, spacing)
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
                if (value.isEmpty()) Text(hint, color = Fg3, fontSize = BODY, maxLines = 1)
                inner()
            },
        )
        if (suffix.isNotEmpty()) {
            Spacer(Modifier.width(6.dp))
            Text(suffix, color = Fg3, fontSize = MICRO, maxLines = 1)
        }
    }
}

