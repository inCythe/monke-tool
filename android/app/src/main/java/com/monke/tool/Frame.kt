package com.monke.tool

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Placeable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay

// The frame around every page: a bar with the pages on top, one with the clients at the left.
// Both float over the background.

private val BAR = 50.dp
private val SIDE = 54.dp
/** From the edge of the screen to the bars and pages. */
internal val EDGE = 14.dp

private val NOTCH_W = 96.dp
private val NOTCH_H = 70.dp

@Composable
internal fun TopBar(model: AppModel, tab: Tab, onSelect: (Tab) -> Unit) {
    if (LocalWidthClass.current == WidthClass.Compact) {
        Row(
            Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 9.dp).height(BAR).panel(RADIUS_BAR).padding(start = 16.dp, end = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Logo(38.dp)
            Text("Monke", Modifier.weight(1f).padding(start = 11.dp), color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.Bold, maxLines = 1)
            StartStop(model)
        }
        return
    }
    val meters = LocalWidthClass.current == WidthClass.Expanded && Style.skin.meters
    val big = Style.skin.bigLogo
    Layout({
        Spacer(Modifier.panel(RADIUS_BAR))
        Row(Modifier.horizontalScroll(rememberScrollState())) { VISIBLE_TABS.forEach { PageTab(it, it == tab) { onSelect(it) } } }
        StartStop(model)
        // The logo in the middle, in a notch of the page's colour.
        Box(Modifier.size(NOTCH_W, NOTCH_H).background(Night, RoundedCornerShape(NOTCH_H / 2)), contentAlignment = Alignment.Center) { Logo(76.dp) }
        Logo(42.dp)
        if (meters) Meters(model)
    }, Modifier.fillMaxWidth()) { parts, room ->
        val any = Constraints(maxHeight = room.maxHeight)
        val x = EDGE.roundToPx()
        val y = 12.dp.roundToPx()
        val high = BAR.roundToPx()
        val gap = 12.dp.roundToPx()
        val w = room.maxWidth
        val bar = parts[0].measure(Constraints.fixed((w - 2 * x).coerceAtLeast(0), high))
        val start = parts[2].measure(any)
        val notch = parts[3].measure(any)
        val small = parts[4].measure(any)
        val load = parts.getOrNull(5)?.measure(any)
        val startX = w - x - 6.dp.roundToPx() - start.width
        // Larger words need the middle for the tabs; then a small logo goes first.
        val wish = parts[1].maxIntrinsicWidth(high)
        val middle = big && x + 8.dp.roundToPx() + wish <= (w - notch.width) / 2 && startX - gap >= (w + notch.width) / 2
        val tabsX = if (middle) x + 8.dp.roundToPx() else x + 18.dp.roundToPx() + small.width + 6.dp.roundToPx()
        val tabs = parts[1].measure(Constraints.fixedHeight(high).copy(maxWidth = (startX - gap - tabsX).coerceAtLeast(0)))
        val loadX = startX - gap - (load?.width ?: 0)
        layout(w, 74.dp.roundToPx()) {
            fun mid(p: Placeable) = y + (high - p.height) / 2
            bar.place(x, y)
            if (middle) notch.place((w - notch.width) / 2, 3.dp.roundToPx()) else small.place(x + 18.dp.roundToPx(), mid(small))
            tabs.place(tabsX, y)
            if (load != null && loadX >= if (middle) (w + notch.width) / 2 else tabsX + tabs.width + gap) load.place(loadX, mid(load))
            start.place(startX, mid(start))
        }
    }
}

@Composable
private fun StartStop(model: AppModel) {
    val running = model.running
    PrimaryButton(
        text = when (model.transition) {
            true -> "Starting…"
            false -> "Stopping…"
            null -> if (running) "Stop" else "Start"
        },
        icon = if (running) Ico.Stop else Ico.Start, danger = running, busy = model.transition != null,
        modifier = Modifier.heightIn(min = 38.dp).semantics { contentDescription = if (running) "Stop monitoring" else "Start monitoring" },
    ) { model.toggleMonitoring() }
}

@Composable
private fun PageTab(t: Tab, on: Boolean, onClick: () -> Unit) {
    val line = animateFloatAsState(if (on) 1f else 0f, moving(120), label = "line")
    Box(
        Modifier.fillMaxHeight().semantics { selected = on }.press(Color.Transparent, role = Role.Tab, onClick = onClick).drawBehind {
            val side = 10.dp.toPx()
            val w = (size.width - 2 * side) * line.value
            if (w > 0f) drawRoundRect(AccentSoft, Offset((size.width - w) / 2, size.height / 2 + 10.dp.toPx()), Size(w, 3.dp.toPx()), CornerRadius(1.5.dp.toPx()))
        }.padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) { FitText(t.label, if (on) Fg else Fg3, TAB, fontWeight = FontWeight.Bold) }
}

private fun loadColor(pct: Int): Color = when {
    pct >= 90 -> Err
    pct >= 75 -> Warn
    else -> Ok
}

/** The phone's RAM, CPU and disk. */
@Composable
internal fun Meters(model: AppModel, modifier: Modifier = Modifier) {
    val live = model.live
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Meter("RAM", (live.ramPct10 + 5) / 10)
        Meter("CPU", live.cpuPct)
        Meter("Disk", live.diskPct)
    }
}

@Composable
private fun Meter(name: String, pct: Int) {
    ResourceMeter(name, pct.takeIf { it >= 0 }?.toDouble())
}

@Composable
internal fun ResourceMeter(name: String, percent: Double?, precise: Boolean = false, detail: String = "") {
    val pct = percent?.coerceIn(0.0, 100.0) ?: 0.0
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(name, color = Fg3, fontSize = MICRO, maxLines = 1)
        Spacer(Modifier.width(6.dp))
        Box(
            Modifier.width(26.dp).height(5.dp).drawBehind {
                val r = CornerRadius(size.height / 2)
                drawRoundRect(Track, cornerRadius = r)
                drawRoundRect(loadColor(pct.toInt()), size = size.copy(width = size.width * (pct / 100).toFloat()), cornerRadius = r)
            },
        )
        Spacer(Modifier.width(6.dp))
        // Room for three digits, so nothing beside it moves.
        val label = if (percent == null) "—" else if (precise && pct < 10) String.format(java.util.Locale.ROOT, "%.1f%%", pct) else "${kotlin.math.round(pct).toInt()}%"
        Text(label, Modifier.widthIn(min = 27.dp), color = Fg, fontSize = MICRO, fontWeight = FontWeight.Bold, maxLines = 1)
        if (detail.isNotEmpty()) {
            Spacer(Modifier.width(3.dp))
            Text(detail, color = Fg2, fontSize = MICRO, maxLines = 1)
        }
    }
}

/** A client's letter on the colour of its state, like a small glossy tile. [on]: with a white ring. */
@Composable
internal fun Badge(letter: String, tone: Tone, size: Dp, modifier: Modifier = Modifier, on: Boolean = false) {
    val back = Night
    Box(
        modifier.size(size).drawWithCache {
            val r = CornerRadius(this.size.width * 0.32f)
            val fill = Brush.linearGradient(
                listOf(lerp(back, tone.color, 0.95f), lerp(back, tone.color, 0.38f)),
                Offset(this.size.width * 0.15f, 0f), Offset(this.size.width * 0.85f, this.size.height),
            )
            val ring = 2.dp.toPx()
            onDrawBehind {
                drawRoundRect(fill, cornerRadius = r)
                if (on) drawRoundRect(
                    Color.White, Offset(-ring / 2, -ring / 2), Size(this.size.width + ring, this.size.height + ring), CornerRadius(r.x + ring / 2), style = Stroke(ring),
                )
            }
        },
        contentAlignment = Alignment.Center,
    ) { FitText(letter, Fg, (size.value * 0.44f).sp, fontWeight = FontWeight.Bold, shadow = SHADOW) }
}

@Composable
internal fun ClientTile(model: AppModel, c: Client, on: Boolean, size: Dp, choose: (String) -> Unit) {
    Badge(
        c.letter, toneOf(c, model.running), size,
        Modifier.semantics { selected = on }.press(Color.Transparent, size * 0.32f, role = Role.Tab, label = "Client ${c.letter}, ${c.name}, ${c.status}") { choose(c.pkg) },
        on,
    )
}

/** Every client, one tap away from any page: down the left side, or in a row on a narrow screen. */
@Composable
internal fun ClientTiles(model: AppModel, opened: String?, rail: Boolean, choose: (String) -> Unit) {
    val tiles: @Composable () -> Unit = {
        model.clients.forEach { c -> key(c.pkg) { ClientTile(model, c, c.pkg == opened, 36.dp, choose) } }
    }
    if (rail) {
        Column(Modifier.padding(start = EDGE, bottom = 12.dp).width(SIDE).fillMaxHeight().panel(RADIUS_BAR), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(
                Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(vertical = 13.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally,
            ) { tiles() }
            FitText("v${model.versionName}", Fg3, 10.sp, Modifier.padding(start = 6.dp, end = 6.dp, top = 4.dp, bottom = 11.dp))
        }
    } else if (model.clients.isNotEmpty()) {
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = 14.dp, end = 14.dp, top = 2.dp, bottom = 9.dp),
            Arrangement.spacedBy(10.dp),
        ) { tiles() }
    }
}

@Composable
internal fun BottomNav(tab: Tab, onSelect: (Tab) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 10.dp).height(56.dp).panel(RADIUS_BAR).padding(5.dp)) {
        VISIBLE_TABS.forEach { t ->
            val on = t == tab
            Column(
                Modifier.weight(1f).fillMaxHeight().semantics { selected = on }
                    .press(if (on) Chosen else Color.Transparent, RADIUS_BAR, role = Role.Tab) { onSelect(t) }.padding(horizontal = 6.dp),
                Arrangement.Center, Alignment.CenterHorizontally,
            ) {
                Icon(t.icon, if (on) AccentSoft else Fg3, 19.dp)
                Spacer(Modifier.height(3.dp))
                FitText(t.label, if (on) Fg else Fg2, MICRO, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}

/** What just happened, for a few seconds at the bottom of the page. */
@Composable
internal fun NoticeHost(model: AppModel, modifier: Modifier) {
    val n = model.notice
    LaunchedEffect(n?.id) {
        if (n != null) {
            delay(if (n.error) 6_000 else 3_500)
            if (model.notice?.id == n.id) model.notice = null
        }
    }
    AnimatedVisibility(n != null, modifier, fadeIn(moving(120)), fadeOut(moving(120))) {
        val shown = n ?: return@AnimatedVisibility
        Row(
            Modifier.padding(horizontal = 12.dp).widthIn(max = 560.dp)
                .press(ButtonFace, label = null) { model.notice = null }.padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (shown.error) Ico.Alert else Ico.Check, if (shown.error) Err else Ok, 16.dp)
            Spacer(Modifier.width(10.dp))
            Text(shown.text, color = Fg, fontSize = META)
        }
    }
}
