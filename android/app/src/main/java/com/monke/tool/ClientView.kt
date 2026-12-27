package com.monke.tool

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.round
import androidx.compose.ui.viewinterop.AndroidView

@Composable
internal fun LiveView(pkg: String, screen: ClientScreen, modifier: Modifier) {
    key(pkg, screen) { AndroidView({ Screens.view(it, pkg, screen) }, modifier) }
}

/** Where the window is and how large; it stays so for the next client. */
internal class WindowPlace {
    var small by mutableStateOf(false)
    /** The window's middle, null = the middle of the page. */
    var middle by mutableStateOf<Offset?>(null)
}

private val TITLE_BAR = 38.dp
private val STATE_BAR = 3.dp
private val EDGE = 8.dp

/** One client, live and ready to use, in a window over whatever page is open. */
@Composable
internal fun ClientWindow(model: AppModel, c: Client, place: WindowPlace, pageWidth: Dp, pageHeight: Dp, leave: () -> Unit) {
    BackHandler(onBack = leave)
    val compact = LocalWidthClass.current == WidthClass.Compact
    val room = pageWidth - EDGE * 2
    val large = minOf(if (compact) room else pageWidth * 0.82f, (pageHeight - EDGE * 2 - TITLE_BAR - STATE_BAR) * (16f / 9f))
    // Any smaller and the buttons leave no space for the name.
    val width = if (place.small) maxOf(large * 0.55f, minOf(340.dp, large)) else large
    val height = width * (9f / 16f) + TITLE_BAR + STATE_BAR

    // Kept as the middle, so the window grows and shrinks on the spot.
    val px = LocalDensity.current.density
    fun inside(at: Offset): Offset {
        val x = (width / 2 + EDGE).value * px
        val y = (height / 2 + EDGE).value * px
        return Offset(
            at.x.coerceIn(x, maxOf(x, pageWidth.value * px - x)),
            at.y.coerceIn(y, maxOf(y, pageHeight.value * px - y)),
        )
    }
    fun now() = inside(place.middle ?: Offset(pageWidth.value * px / 2, pageHeight.value * px / 2))
    val middle = now()
    // Reads the place again: several moves can come between two drawings.
    val move by rememberUpdatedState { by: Offset -> place.middle = now() + by }

    val entry = remember { Animatable(0f) }
    LaunchedEffect(Unit) { entry.animateTo(1f, tween(160)) }
    val shape = RoundedCornerShape(RADIUS)
    Column(
        Modifier.offset { (middle - Offset((width / 2).value * px, (height / 2).value * px)).round() }
            .width(width)
            .graphicsLayer {
                alpha = entry.value
                scaleX = 0.94f + 0.06f * entry.value
                scaleY = scaleX
            }
            .shadow(18.dp, shape).clip(shape).background(Surface3).border(1.dp, LineStrong, shape)
            // The cards underneath must not get these touches.
            .pointerInput(Unit) {},
    ) {
        val drag = Modifier.pointerInput(Unit) {
            detectDragGestures { change, by ->
                change.consume()
                move(by)
            }
        }
        TitleBar(model, c, place, roomy = width >= 600.dp, drag, leave)
        val look = model.lookOf(c)
        StateBar(look)
        key(c.pkg) { Picture(model, c, Modifier.fillMaxWidth(), live = true) }
    }
}

@Composable
private fun TitleBar(model: AppModel, c: Client, place: WindowPlace, roomy: Boolean, modifier: Modifier, leave: () -> Unit) {
    val look = model.lookOf(c)
    val free = model.pending[c.pkg] == null
    val state = listOf(look.word, look.time).filter { it.isNotEmpty() }.joinToString(", ")
    val color = if (look.bad) Err else Fg2
    Row(modifier.fillMaxWidth().height(TITLE_BAR).padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Letter(c)
        Spacer(Modifier.width(8.dp))
        if (roomy) {
            FitText(c.name, Fg, BODY, Modifier.weight(1f, fill = false), FontWeight.SemiBold)
            Spacer(Modifier.width(12.dp))
            FitText(state, color, META, Modifier.weight(1f))
            if (look.more.isNotEmpty()) FitText(look.more, look.moreColor, META, Modifier.weight(1f))
        } else {
            Column(Modifier.weight(1f).padding(end = 6.dp)) {
                FitText(c.name, Fg, META, Modifier.fillMaxWidth(), FontWeight.SemiBold)
                FitText(state, color, MICRO, Modifier.fillMaxWidth())
            }
        }
        if (c.open && !c.outside) IconAction(Ico.Back, "Back key") { Screens.back(c.pkg) }
        mainActions(c).forEach { a ->
            IconAction(a.icon, "${a.label}, ${c.name}", enabled = free) { model.act(c.pkg, c.name, a.label, a.call) }
        }
        MoreMenu(model, c)
        Box(Modifier.padding(horizontal = 4.dp).width(1.dp).height(18.dp).background(LineStrong))
        IconAction(if (place.small) Ico.Larger else Ico.Smaller, if (place.small) "Larger window" else "Smaller window") { place.small = !place.small }
        IconAction(Ico.X, "Close the window, the client stays open") { leave() }
    }
}
