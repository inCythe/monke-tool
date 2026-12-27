package com.monke.tool

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView

@Composable
internal fun LiveView(pkg: String, screen: ClientScreen, touch: Boolean, modifier: Modifier) {
    key(pkg, screen, touch) { AndroidView({ Screens.view(it, pkg, screen, touch) }, modifier) }
}

/** One client, large and ready to use; the others stay in sight at the side. */
@Composable
internal fun ClientPage(model: AppModel, c: Client, open: (String) -> Unit, leave: () -> Unit) {
    BackHandler(onBack = leave)
    if (LocalWidthClass.current == WidthClass.Compact) {
        Column(Modifier.fillMaxSize().padding(8.dp)) {
            key(c.pkg) { Picture(model, c, Modifier.fillMaxWidth(), touch = true) }
            Side(model, c, open, leave, Modifier.fillMaxWidth().padding(top = 8.dp).weight(1f))
        }
    } else {
        Row(Modifier.fillMaxSize().padding(8.dp)) {
            Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.Center) {
                key(c.pkg) { Picture(model, c, Modifier, touch = true) }
            }
            Side(model, c, open, leave, Modifier.width(176.dp).fillMaxHeight().padding(start = 8.dp))
        }
    }
}

@Composable
private fun Side(model: AppModel, c: Client, open: (String) -> Unit, leave: () -> Unit, modifier: Modifier) {
    val look = model.lookOf(c)
    val free = model.pending[c.pkg] == null
    val wide = Modifier.fillMaxWidth()
    Column(modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        GhostButton("All clients", Ico.Grid, modifier = wide, onClick = leave)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(c.letter, color = Fg3, fontSize = SUBTITLE, fontFamily = Display, fontWeight = FontWeight.Bold)
            Spacer(Modifier.width(8.dp))
            Text(c.name, color = Fg, fontSize = BODY, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            MoreMenu(model, c)
        }
        StateLabel(look.word, look.tone.color, if (look.tone == Tone.Bad) Err else Fg)
        if (look.more.isNotEmpty()) Text(look.more, color = look.moreColor, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis)
        mainActions(c).forEach { a ->
            GhostButton(a.label, a.icon, enabled = free, modifier = wide) { model.act(c.pkg, c.name, a.label, a.call) }
        }
        if (c.open && !c.outside) GhostButton("Back key", Ico.Back, modifier = wide) { Screens.back(c.pkg) }
        model.clients.filter { it.pkg != c.pkg && it.open && !it.outside }.forEach { o -> key(o.pkg) { Small(model, o) { open(o.pkg) } } }
    }
}

@Composable
private fun Small(model: AppModel, c: Client, open: () -> Unit) {
    val look = model.lookOf(c)
    val shape = RoundedCornerShape(RADIUS_SM)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Surface2).border(1.dp, look.edge ?: Line, shape)
            .clickable(role = Role.Button, onClick = open).semantics { contentDescription = "Switch to client ${c.letter}" },
    ) {
        Picture(model, c, Modifier.fillMaxWidth())
        Row(Modifier.padding(horizontal = 8.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
            Dot(look.tone.color, 8.dp)
            Spacer(Modifier.width(7.dp))
            Text("${c.letter}  ${c.name}", color = Fg, fontSize = MICRO, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}
