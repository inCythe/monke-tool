package com.monke.tool

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

// The frame around every page: pages on top, clients at the left.

private val RAIL = 54.dp

@Composable
internal fun TopBar(model: AppModel, tab: Tab, onSelect: (Tab) -> Unit) {
    val wc = LocalWidthClass.current
    Row(Modifier.fillMaxWidth().height(46.dp).padding(end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.width(RAIL), contentAlignment = Alignment.Center) { Mark(40.dp) }
        if (wc == WidthClass.Compact) {
            Text("Monke", Modifier.weight(1f), color = Fg, fontSize = SUBTITLE, fontWeight = FontWeight.Bold, maxLines = 1)
        } else {
            WithMeters(Modifier.weight(1f), if (wc == WidthClass.Expanded && Style.skin.meters) model else null) {
                Row(Modifier.horizontalScroll(rememberScrollState())) { Tab.entries.forEach { PageTab(it, it == tab) { onSelect(it) } } }
            }
        }
        Spacer(Modifier.width(7.dp))
        Session(model)
        Spacer(Modifier.width(7.dp))
        val running = model.running
        PrimaryButton(
            text = when (model.transition) {
                true -> "Starting…"
                false -> "Stopping…"
                null -> if (running) "Stop" else "Start"
            },
            icon = if (running) Ico.Stop else Ico.Start, danger = running, busy = model.transition != null,
            modifier = Modifier.semantics { contentDescription = if (running) "Stop monitoring" else "Start monitoring" },
        ) { model.toggleMonitoring() }
    }
}

/** The tabs, and the meters at the end if there is room for all of them. Start and Stop always keep theirs. */
@Composable
private fun WithMeters(modifier: Modifier, model: AppModel?, tabs: @Composable () -> Unit) {
    Layout({
        tabs()
        if (model != null) Meters(model)
    }, modifier) { parts, room ->
        val left = parts[0].measure(room.copy(minWidth = 0))
        val right = parts.getOrNull(1)?.measure(Constraints(maxHeight = room.maxHeight))
        layout(room.maxWidth, room.maxHeight) {
            left.place(0, (room.maxHeight - left.height) / 2)
            if (right != null && left.width + 7.dp.roundToPx() + right.width <= room.maxWidth) {
                right.place(room.maxWidth - right.width, (room.maxHeight - right.height) / 2)
            }
        }
    }
}

@Composable
private fun PageTab(t: Tab, on: Boolean, onClick: () -> Unit) {
    val line = animateFloatAsState(if (on) 1f else 0f, moving(120), label = "line")
    Box(
        Modifier.fillMaxHeight().semantics { selected = on }.press(Color.Transparent, role = Role.Tab, onClick = onClick).drawBehind {
            val side = 11.dp.toPx()
            val w = (size.width - 2 * side) * line.value
            if (w > 0f) drawRoundRect(
                Brush.horizontalGradient(listOf(AccentSoft, Accent), side, size.width - side),
                Offset((size.width - w) / 2, size.height - 6.dp.toPx()), Size(w, 2.dp.toPx()), CornerRadius(1.dp.toPx()),
            )
        }.padding(horizontal = 11.dp),
        contentAlignment = Alignment.Center,
    ) { FitText(t.label, if (on) Fg else Fg2, TAB, fontWeight = FontWeight.SemiBold) }
}

/** How long Monke has looked after the clients. Its own function, so a tick redraws only this. */
@Composable
private fun Session(model: AppModel) {
    if (!model.running) return
    Row(Modifier.height(28.dp).background(Pill, RoundedCornerShape(RADIUS_XS)).padding(horizontal = 9.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(Ico.Clock, Fg3, 13.dp)
        Spacer(Modifier.width(6.dp))
        Text(fmtSession(model.stat.uptimeSecs), color = Fg, fontSize = META, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}

private fun loadColor(pct: Int): Color = when {
    pct >= 90 -> Err
    pct >= 75 -> Warn
    else -> Ok
}

/** The phone's RAM, CPU and disk in one pill. */
@Composable
internal fun Meters(model: AppModel, modifier: Modifier = Modifier) {
    val live = model.live
    Row(
        modifier.height(28.dp).background(Pill, RoundedCornerShape(RADIUS_XS)).padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        listOf("RAM" to (live.ramPct10 + 5) / 10, "CPU" to live.cpuPct, "Disk" to live.diskPct).forEach { (name, pct) ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(name, color = Fg3, fontSize = MICRO, maxLines = 1)
                Spacer(Modifier.width(5.dp))
                Box(
                    Modifier.width(24.dp).height(4.dp).drawBehind {
                        val r = CornerRadius(size.height / 2)
                        drawRoundRect(Raised, cornerRadius = r)
                        drawRoundRect(loadColor(pct), size = size.copy(width = size.width * (pct / 100f).coerceIn(0f, 1f)), cornerRadius = r)
                    },
                )
                Spacer(Modifier.width(5.dp))
                // Room for three digits, so nothing beside it moves.
                Text("$pct%", Modifier.widthIn(min = 27.dp), color = Fg, fontSize = MICRO, fontWeight = FontWeight.SemiBold, maxLines = 1)
            }
        }
    }
}

/** A client's letter with the colour of its state. */
@Composable
internal fun ClientTile(model: AppModel, c: Client, on: Boolean, size: Dp, choose: (String) -> Unit) {
    val tone = toneOf(c, model.running)
    Box(
        Modifier.size(size).semantics { selected = on }
            .press(if (on) ChosenHigh else Tile, role = Role.Tab, label = "Client ${c.letter}, ${c.name}, ${c.status}") { choose(c.pkg) }
            .drawBehind {
                val r = 3.5.dp.toPx()
                val edge = size.toPx() / 8
                drawCircle(tone.color, r, Offset(this.size.width - r - edge, r + edge))
            },
        contentAlignment = Alignment.Center,
    ) { Text(c.letter, color = if (c.isOpen || on) Fg else Fg3, fontSize = SUBTITLE, fontWeight = FontWeight.Bold) }
}

/** Every client, one tap away from any page: down the left side, or in a row on a narrow screen. */
@Composable
internal fun ClientTiles(model: AppModel, opened: String?, rail: Boolean, choose: (String) -> Unit) {
    val tiles: @Composable () -> Unit = {
        model.clients.forEach { c -> ClientTile(model, c, c.pkg == opened, if (rail) 40.dp else 38.dp, choose) }
    }
    if (rail) {
        Column(Modifier.width(RAIL).fillMaxHeight(), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(
                Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(vertical = 8.dp),
                Arrangement.spacedBy(7.dp), Alignment.CenterHorizontally,
            ) { tiles() }
            FitText("v${model.versionName}", Fg3, MICRO, Modifier.padding(start = 4.dp, end = 4.dp, bottom = 9.dp))
        }
    } else if (model.clients.isNotEmpty()) {
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = 12.dp, end = 12.dp, bottom = 8.dp),
            Arrangement.spacedBy(7.dp),
        ) { tiles() }
    }
}

@Composable
internal fun BottomNav(tab: Tab, onSelect: (Tab) -> Unit) {
    Row(Modifier.fillMaxWidth().height(54.dp).background(Chrome).padding(horizontal = 6.dp, vertical = 5.dp)) {
        Tab.entries.forEach { t ->
            val on = t == tab
            Column(
                Modifier.weight(1f).fillMaxHeight().semantics { selected = on }
                    .press(if (on) Chosen else Color.Transparent, role = Role.Tab) { onSelect(t) }.padding(horizontal = 4.dp),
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
            Modifier.padding(horizontal = 12.dp).widthIn(max = 560.dp).clip(RoundedCornerShape(RADIUS_SM))
                .press(Raised, label = null) { model.notice = null }.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (shown.error) Ico.Alert else Ico.Check, if (shown.error) Err else Ok, 16.dp)
            Spacer(Modifier.width(10.dp))
            Text(shown.text, color = Fg, fontSize = META)
        }
    }
}
