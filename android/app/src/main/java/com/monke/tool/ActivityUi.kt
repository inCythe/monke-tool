package com.monke.tool

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

private enum class LogFilter(val label: String, val match: (String) -> Boolean) {
    All("All", { true }),
    Actions("Actions", { it.startsWith("ACT", true) || it.startsWith("OK", true) }),
    Warnings("Warnings", { it.startsWith("WARN", true) || it.startsWith("ERR", true) }),
    Errors("Errors", { it.startsWith("ERR", true) }),
}

@Composable
private fun FilterChip(text: String, count: Int, on: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .clip(RoundedCornerShape(RADIUS_SM))
            .background(if (on) Accent else Surface3)
            .clickable(role = Role.Tab) { onClick() }
            .padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, color = if (on) OnAccent else Fg2, fontSize = META, fontWeight = FontWeight.Medium)
        Spacer(Modifier.width(6.dp))
        Text("$count", color = if (on) OnAccent.copy(alpha = 0.6f) else Fg3, fontSize = MICRO)
    }
}

@Composable
internal fun ActivityPage(model: AppModel) {
    var filter by remember { mutableStateOf(LogFilter.All) }
    val compact = LocalWidthClass.current == WidthClass.Compact
    val all = model.logs
    val shown = remember(all, filter) { all.filter { filter.match(it.level) }.asReversed() }

    Column(Modifier.fillMaxSize()) {
        PageHeader("Activity", "Engine log, newest first")
        Spacer(Modifier.height(12.dp))
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            LogFilter.entries.forEach { lf ->
                FilterChip(lf.label, all.count { lf.match(it.level) }, filter == lf) { filter = lf }
            }
        }
        Spacer(Modifier.height(12.dp))
        if (shown.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text(if (all.isEmpty()) "Nothing logged yet" else "No entries for this filter", color = Fg3, fontSize = BODY)
            }
            return@Column
        }
        Box(Modifier.weight(1f)) {
            ListCard {
                LazyColumn(Modifier.fillMaxSize()) {
                    itemsIndexed(shown, key = { i, l -> "${all.size - i}|${l.at}|${l.msg.hashCode()}" }) { i, line ->
                        LogRow(line, compact)
                        if (i < shown.lastIndex) Divider()
                    }
                }
            }
        }
        Spacer(Modifier.height(14.dp))
    }
}

@Composable
private fun LogRow(line: LogLine, compact: Boolean) {
    val color = levelColor(line.level)
    if (compact) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 9.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Pill(line.level, color)
                Spacer(Modifier.width(8.dp))
                Text(line.at, color = Fg3, fontSize = MICRO, fontFamily = FontFamily.Monospace)
            }
            Spacer(Modifier.height(4.dp))
            Text(line.msg, color = Fg, fontSize = META)
        }
    } else {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Text(line.at, color = Fg3, fontSize = MICRO, fontFamily = FontFamily.Monospace, modifier = Modifier.width(72.dp).padding(top = 3.dp))
            Box(Modifier.width(56.dp)) { Pill(line.level, color) }
            Spacer(Modifier.width(8.dp))
            Text(line.msg, color = Fg, fontSize = META, modifier = Modifier.weight(1f).padding(top = 1.dp))
        }
    }
}
