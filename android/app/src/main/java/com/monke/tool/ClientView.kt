package com.monke.tool

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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

private val HEADER = 34.dp
/** Name, state and extra text below each other. */
private val HEADER_TALL = 58.dp
private val BUTTONS = 112.dp
private val BUTTON = 34.dp
private val BUTTON_GAP = 7.dp
private val EDGE = 12.dp
private val PAD = 12.dp
private val GAP = 10.dp

@Composable
private fun SaveLogs(model: AppModel, c: Client, start: Boolean, modifier: Modifier) {
    GroupButton(
        if (model.savingLogs) "Saving…" else "Save logs", Ico.Download, BODY, modifier.height(BUTTON),
        busy = model.savingLogs, start = start,
    ) {
        model.saveLogs(listOf(c))
    }
}

@Composable
private fun ClearLogs(model: AppModel, c: Client, start: Boolean, modifier: Modifier) {
    val (armed, confirm) = rememberConfirm()
    GroupButton(
        if (model.clearingLogs) "Clearing…" else if (armed != null) "Sure?" else "Clear logs", Ico.Trash, BODY, modifier.height(BUTTON),
        color = if (armed != null) Err else Fg, enabled = !model.savingLogs, busy = model.clearingLogs, start = start,
    ) {
        if (confirm(c.pkg)) model.clearLogs(listOf(c))
    }
}

/** All clients, to go from one to the next without closing the large view. */
@Composable
private fun Switcher(model: AppModel, shown: String, modifier: Modifier, show: (String) -> Unit) {
    Row(modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
        model.clients.forEach { c -> ClientTile(model, c, c.pkg == shown, HEADER) { if (it != shown) show(it) } }
    }
}

/** One client, live and ready to use, over the darkened page. The rail beside it stays usable. */
@Composable
internal fun ClientPreview(
    model: AppModel, client: Client, pageWidth: Dp, pageHeight: Dp, show: (String) -> Unit, leave: () -> Unit,
) {
    // The fps change all the time; TimeLine reads them itself.
    val c = client.copy(fps = 0)
    val tall = pageHeight > pageWidth
    val others = model.clients.size > 1
    val columns = if (LocalWidthClass.current == WidthClass.Compact) 2 else 3
    val header = if (tall) HEADER_TALL else HEADER
    val aroundW = (EDGE + PAD) * 2 + if (tall) 0.dp else GAP + BUTTONS
    // A signed-in client has six buttons.
    val buttonsH = (BUTTON + BUTTON_GAP) * (6 / columns) - BUTTON_GAP
    val aroundH = (EDGE + PAD) * 2 + header + GAP + if (tall) GAP + buttonsH + BUTTON_GAP + BUTTON + (if (others) HEADER + GAP else 0.dp) else 0.dp
    val picture = minOf(pageWidth - aroundW, (pageHeight - aroundH) * (16f / 9f))
    val entry = remember { Animatable(0f) }
    LaunchedEffect(Unit) { entry.animateTo(1f, moving(140)) }
    val look = model.watch(c) { lookOf(c, live = true) }
    Box(
        Modifier.fillMaxSize().graphicsLayer { alpha = entry.value }.background(Night.copy(alpha = 0.7f))
            .clickable(interactionSource = null, indication = null, onClickLabel = "Close the large view", onClick = leave),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            Modifier.width(picture + PAD * 2 + if (tall) 0.dp else GAP + BUTTONS).clip(RoundedCornerShape(RADIUS)).background(Chrome)
                // Only a tap beside the panel closes it.
                .pointerInput(Unit) { detectTapGestures { } }.padding(PAD),
        ) {
            Row(Modifier.fillMaxWidth().height(header)) {
                if (tall) {
                    Column(Modifier.weight(1f).padding(end = 10.dp)) {
                        FitText(c.name, Fg, TITLE, fontWeight = FontWeight.Bold, lineHeight = 24.sp)
                        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                            State(model, look)
                            TimeLine(model, c.pkg, META)
                        }
                        More(model, look, META)
                    }
                } else {
                    Row(
                        Modifier.weight(1f).fillMaxHeight().padding(end = 10.dp),
                        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                    ) {
                        FitText(c.name, Fg, TITLE, fontWeight = FontWeight.Bold)
                        State(model, look)
                        TimeLine(model, c.pkg, META)
                        More(model, look, META)
                    }
                    if (others) Switcher(model, c.pkg, Modifier.widthIn(max = picture / 2).padding(end = 10.dp), show)
                }
                IconAction(Ico.X, "Close the large view, the client stays open", back = Raised, onClick = leave)
            }
            Spacer(Modifier.height(GAP))
            if (tall && others) {
                Switcher(model, c.pkg, Modifier.fillMaxWidth(), show)
                Spacer(Modifier.height(GAP))
            }
            val live: @Composable () -> Unit = {
                Box(Modifier.width(picture).clip(RoundedCornerShape(RADIUS_XS))) {
                    key(c.pkg) { Picture(model, c, Modifier.fillMaxWidth(), live = true) }
                    CountdownBar(model, look, Modifier.align(Alignment.BottomStart))
                }
            }
            if (tall) {
                live()
                Spacer(Modifier.height(GAP))
                Actions(model, c, BODY, BUTTON, BUTTON_GAP, columns)
                Spacer(Modifier.height(BUTTON_GAP))
                Row(horizontalArrangement = Arrangement.spacedBy(BUTTON_GAP)) {
                    SaveLogs(model, c, start = false, Modifier.weight(1f))
                    ClearLogs(model, c, start = false, Modifier.weight(1f))
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(GAP)) {
                    live()
                    Column(Modifier.width(BUTTONS)) {
                        Actions(model, c, BODY, BUTTON, BUTTON_GAP)
                        Spacer(Modifier.height(BUTTON_GAP))
                        SaveLogs(model, c, start = true, Modifier.fillMaxWidth())
                        Spacer(Modifier.height(BUTTON_GAP))
                        ClearLogs(model, c, start = true, Modifier.fillMaxWidth())
                    }
                }
            }
        }
    }
}
