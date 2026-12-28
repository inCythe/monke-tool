package com.monke.tool

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.math.ceil
import kotlin.math.roundToInt

/** The game on the client's screen, as large as fits; its title bar and what else is around it is cut off. */
@Composable
internal fun LiveView(pkg: String, screen: ClientScreen, modifier: Modifier) {
    val game = screen.game
    Box(modifier, contentAlignment = Alignment.Center) {
        // Only another screen needs a new view, not another part of it.
        key(pkg, screen.number, screen.w, screen.h) {
            AndroidView(
                { Screens.view(it, pkg, screen) },
                Modifier.layout { view, room ->
                    val fill = wide(game.w, game.h)
                    val w = if (fill) room.maxWidth else minOf(room.maxWidth, room.maxHeight * game.w / game.h)
                    val h = if (fill) room.maxHeight else minOf(room.maxHeight, room.maxWidth * game.h / game.w)
                    val v = view.measure(Constraints.fixed(w, h))
                    layout(w, h) { v.place(0, 0) }
                }.clipToBounds().layout { view, room ->
                    val sx = room.maxWidth / game.w.toFloat()
                    val sy = room.maxHeight / game.h.toFloat()
                    val v = view.measure(Constraints.fixed(ceil(screen.w * sx).toInt(), ceil(screen.h * sy).toInt()))
                    layout(room.maxWidth, room.maxHeight) { v.place(-(game.left * sx).roundToInt(), -(game.top * sy).roundToInt()) }
                },
            )
        }
    }
}

private val HEADER = 38.dp
private val BUTTONS = 118.dp
private val EDGE = 26.dp
private val PAD = 10.dp
private val GAP = 10.dp

/** One client, live and ready to use, in the middle of the darkened page. */
@Composable
internal fun ClientPreview(model: AppModel, c: Client, pageWidth: Dp, pageHeight: Dp, open: (String) -> Unit, leave: () -> Unit) {
    BackHandler(onBack = leave)
    val compact = LocalWidthClass.current == WidthClass.Compact
    val chromeW = EDGE * 2 + PAD * 2 + BUTTONS + GAP
    val chromeH = EDGE * 2 + PAD * 2 + HEADER + 6.dp + if (compact) HEADER else 0.dp
    val picture = minOf(pageWidth - chromeW, (pageHeight - chromeH) * (16f / 9f))
    val width = picture + BUTTONS + GAP + PAD * 2
    val entry = remember { Animatable(0f) }
    LaunchedEffect(Unit) { entry.animateTo(1f, tween(140)) }
    val look = model.lookOf(c)
    Box(
        Modifier.fillMaxSize().graphicsLayer { alpha = entry.value }.background(Color.Black.copy(alpha = 0.8f))
            .clickable(interactionSource = null, indication = null, onClickLabel = "Back to all clients", onClick = leave),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            Modifier.width(width).panel().padding(PAD)
                // Only a tap beside the panel closes it.
                .pointerInput(Unit) { detectTapGestures { } },
        ) {
            Column(Modifier.width(picture)) {
                Row(Modifier.fillMaxWidth().height(HEADER), verticalAlignment = Alignment.CenterVertically) {
                    if (compact) {
                        Column(Modifier.weight(1f).padding(end = 8.dp)) {
                            FitText(c.name, Fg, META, fontWeight = FontWeight.SemiBold)
                            FitText(listOf(look.word, look.time, look.more).filter { it.isNotEmpty() }.joinToString(", "), if (look.bad) Err else Fg2, MICRO)
                        }
                    } else {
                        Row(Modifier.weight(1f).padding(end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(c.name, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1, softWrap = false)
                            Spacer(Modifier.width(12.dp))
                            State(look)
                            if (look.time.isNotEmpty()) {
                                Spacer(Modifier.width(12.dp))
                                Icon(Ico.Clock, Fg3, 13.dp)
                                Spacer(Modifier.width(5.dp))
                                Text(look.time, color = Fg2, fontSize = META, maxLines = 1, softWrap = false)
                            }
                            Spacer(Modifier.width(12.dp))
                            FitText(look.more, look.moreColor, META, Modifier.weight(1f))
                        }
                        Others(model, c, open)
                        Spacer(Modifier.width(10.dp))
                        // A line keeps the X from reading as one more client letter.
                        Box(Modifier.width(1.dp).height(18.dp).background(LineStrong))
                        Spacer(Modifier.width(6.dp))
                    }
                    IconAction(Ico.X, "Back to all clients, this one stays open", Fg, back = Surface3) { leave() }
                }
                Spacer(Modifier.height(6.dp))
                Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(RADIUS_SM))) {
                    key(c.pkg) { Picture(model, c, Modifier.fillMaxWidth(), live = true) }
                    if (look.left < 1f) Box(Modifier.align(Alignment.BottomStart).matchParentSize(), contentAlignment = Alignment.BottomStart) { StateBar(look) }
                }
                if (compact) {
                    Spacer(Modifier.height(6.dp))
                    Others(model, c, open)
                }
            }
            Spacer(Modifier.width(GAP))
            ActionColumn(
                model, c,
                Modifier.width(BUTTONS),
                fontSize = if (compact) MICRO else BODY,
                height = if (compact) 26.dp else 38.dp,
            )
        }
    }
}

/** The letters of the open clients, to go from one to the next. */
@Composable
private fun Others(model: AppModel, c: Client, open: (String) -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        model.clients.filter { it.pkg == c.pkg || it.open && !it.outside }.forEach { o ->
            val on = o.pkg == c.pkg
            Box(
                Modifier.size(32.dp).clip(RoundedCornerShape(RADIUS_SM)).background(if (on) Accent else Surface4)
                    .clickable(role = Role.Tab) { open(o.pkg) }.semantics { contentDescription = "Client ${o.letter}, ${o.name}" },
                contentAlignment = Alignment.Center,
            ) { Text(o.letter, color = if (on) OnAccent else Fg2, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold) }
        }
    }
}
