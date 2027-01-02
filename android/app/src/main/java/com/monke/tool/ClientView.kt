package com.monke.tool

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.material3.Text
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
        if (Screens.visible[pkg] != true) {
            Box(Modifier.fillMaxSize().background(Night), contentAlignment = Alignment.Center) {
                Text(if (Screens.visible[pkg] == false) "Client is not in front on its display" else "Waiting for client display…", color = Fg3)
            }
        }

    }
}

private val HEADER = 36.dp
/** Name and state below each other. */
private val HEADER_TALL = 46.dp
private val BUTTONS = 150.dp
private val PAD = 12.dp
private val GAP = 11.dp
/** Every action of a signed-in client, both for its avatar and both for its logs. */
private const val ALL_BUTTONS = 12
private val APP = 34.dp

@Composable
private fun SaveLogs(model: AppModel, c: Client, start: Boolean, modifier: Modifier) {
    GroupButton(
        if (model.savingLogs) "Saving…" else "Save logs", Ico.Download, BODY, modifier,
        busy = model.savingLogs, start = start,
    ) {
        model.saveLogs(listOf(c))
    }
}

@Composable
private fun ClearLogs(model: AppModel, c: Client, start: Boolean, modifier: Modifier) {
    val (armed, confirm) = rememberConfirm()
    GroupButton(
        if (model.clearingLogs) "Clearing…" else if (armed != null) "Sure?" else "Clear logs", Ico.Trash, BODY, modifier,
        color = if (armed != null) Err else Fg, enabled = !model.savingLogs, busy = model.clearingLogs, start = start,
    ) {
        if (confirm(c.pkg)) model.clearLogs(listOf(c))
    }
}

/** [back]: the avatar from before the first random one. */
@Composable
private fun AvatarButton(model: AppModel, c: Client, back: Boolean, start: Boolean, modifier: Modifier) {
    val label = if (back) "Old avatar" else "Random avatar"
    val doing = model.pending[c.pkg]
    GroupButton(
        label, if (back) Ico.Undo else Ico.Shirt, BODY, modifier,
        enabled = doing == null || doing == label, busy = doing == label, start = start,
    ) {
        model.avatar(c, label, back)
    }
}

/** All clients, to go from one to the next without closing the large view. */
@Composable
private fun Switcher(model: AppModel, shown: String, modifier: Modifier, show: (String) -> Unit) {
    Row(modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 2.dp, vertical = 2.dp), Arrangement.spacedBy(9.dp), Alignment.CenterVertically) {
        model.clients.forEach { c -> ClientTile(model, c, c.pkg == shown, 32.dp) { if (it != shown) show(it) } }
    }
}

/** One client, live and ready to use, in place of the page. The bars around it stay usable. */
@Composable
internal fun ClientPreview(
    model: AppModel, client: Client, pageWidth: Dp, pageHeight: Dp, show: (String) -> Unit, leave: () -> Unit,
) {
    // The fps change all the time; TimeLine reads them itself.
    val c = client.copy(fps = 0)
    val tall = pageHeight > pageWidth
    val entry = remember { Animatable(0f) }
    LaunchedEffect(Unit) { entry.animateTo(1f, moving(140)) }
    val look = model.watch(c) { lookOf(c, live = true) }
    Column(
        Modifier.fillMaxSize().graphicsLayer { alpha = entry.value }.panel().glow(look.tone.color, RADIUS)
            // Nothing behind it can be touched.
            .pointerInput(Unit) { detectTapGestures { } }.padding(PAD),
    ) {
        if (tall) Tall(model, c, look, pageWidth - PAD * 2, show, leave) else Wide(model, c, look, pageWidth - PAD * 2, pageHeight - PAD * 2, show, leave)
    }
}

@Composable
private fun Leave(leave: () -> Unit) = IconAction(Ico.X, "Close the large view, the client stays open", back = ButtonFace, onClick = leave)

@Composable
private fun Live(model: AppModel, c: Client, look: Look, width: Dp) {
    Box(Modifier.width(width).clip(RoundedCornerShape(RADIUS_XS))) {
        key(c.pkg) { Picture(model, c, Modifier.fillMaxWidth()) }
        CountdownBar(model, look, Modifier.align(Alignment.BottomStart))
    }
}

@Composable
private fun Wide(model: AppModel, c: Client, look: Look, width: Dp, height: Dp, show: (String) -> Unit, leave: () -> Unit) {
    val high = height - HEADER - GAP
    val picture = minOf(width - GAP - BUTTONS, high * (16f / 9f))
    Row(Modifier.fillMaxWidth().height(HEADER), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).padding(start = 4.dp, end = 10.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            FitText(c.name, Fg, TITLE, fontWeight = FontWeight.Bold)
            State(model, look)
            TimeLine(model, c.pkg, META)
            More(model, look, META)
        }
        if (model.clients.size > 1) Switcher(model, c.pkg, Modifier.widthIn(max = width / 2).padding(end = 6.dp), show)
        Leave(leave)
    }
    Spacer(Modifier.height(GAP))
    // As high as fits below each other, and never too low to hit.
    val app = Style.skin.appNames
    val gap = if (high < 340.dp) 4.dp else if (high < 410.dp) 5.dp else 7.dp
    val button = ((high - (if (app) APP else 0.dp) - gap * ALL_BUTTONS) / ALL_BUTTONS).coerceIn(25.dp, 36.dp)
    Row(horizontalArrangement = Arrangement.spacedBy(GAP)) {
        Live(model, c, look, picture)
        Column(Modifier.weight(1f).height(high)) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), Arrangement.spacedBy(gap)) {
                ClientResourceInfo(c.pkg)
                RenderAdapterInfo(model, c.pkg)
                Actions(model, c, BODY, button, gap, all = true)
                if (c.user != null) {
                    AvatarButton(model, c, back = false, start = true, Modifier.fillMaxWidth().height(button))
                    AvatarButton(model, c, back = true, start = true, Modifier.fillMaxWidth().height(button))
                }
                SaveLogs(model, c, start = true, Modifier.fillMaxWidth().height(button))
                ClearLogs(model, c, start = true, Modifier.fillMaxWidth().height(button))
            }
            if (app) App(c.pkg, Modifier.padding(start = 14.dp))
        }
    }
}

@Composable
private fun Tall(model: AppModel, c: Client, look: Look, width: Dp, show: (String) -> Unit, leave: () -> Unit) {
    Row(Modifier.fillMaxWidth().height(HEADER_TALL)) {
        Column(Modifier.weight(1f).padding(start = 4.dp, end = 10.dp)) {
            FitText(c.name, Fg, TITLE, fontWeight = FontWeight.Bold, lineHeight = 24.sp)
            Row(horizontalArrangement = Arrangement.spacedBy(9.dp), verticalAlignment = Alignment.CenterVertically) {
                State(model, look)
                TimeLine(model, c.pkg, META)
                More(model, look, META)
            }
        }
        Leave(leave)
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), Arrangement.spacedBy(GAP)) {
        // The tiles above the page do the same.
        if (model.clients.size > 1 && !Style.skin.tiles) Switcher(model, c.pkg, Modifier.fillMaxWidth(), show)
        ClientResourceInfo(c.pkg)
        RenderAdapterInfo(model, c.pkg)
        Live(model, c, look, width)
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Actions(model, c, BODY, 36.dp, 7.dp, if (LocalWidthClass.current == WidthClass.Compact) 2 else 3, all = true)
            if (c.user != null) Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                AvatarButton(model, c, back = false, start = false, Modifier.weight(1f).height(36.dp))
                AvatarButton(model, c, back = true, start = false, Modifier.weight(1f).height(36.dp))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                SaveLogs(model, c, start = false, Modifier.weight(1f).height(36.dp))
                ClearLogs(model, c, start = false, Modifier.weight(1f).height(36.dp))
            }
        }
        if (Style.skin.appNames) App(c.pkg, Modifier.padding(start = 4.dp))
    }
}

/** Which app the client is: its name on the phone, and its package. */
@Composable
private fun App(pkg: String, modifier: Modifier) {
    val name = appName(pkg)
    Column(modifier.heightIn(min = APP), Arrangement.Bottom) {
        FitText(name, Fg, BODY, fontWeight = FontWeight.Bold, lineHeight = 17.sp)
        if (name != pkg) FitText(pkg, Fg3, MICRO, lineHeight = 14.sp)
    }
}
