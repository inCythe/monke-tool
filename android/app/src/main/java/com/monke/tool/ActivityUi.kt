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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

private enum class LogFilter(val label: String, val match: (String) -> Boolean) {
    All("All", { true }),
    Actions("Actions", { it.startsWith("ACT", true) || it.startsWith("OK", true) }),
    Problems("Problems", { it.startsWith("WARN", true) || it.startsWith("ERR", true) }),
    Errors("Errors", { it.startsWith("ERR", true) }),
}

@Composable
private fun FilterChip(text: String, count: Int, on: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .clip(RoundedCornerShape(RADIUS_SM))
            .background(if (on) Surface4 else Color.Transparent)
            .clickable(role = Role.Tab) { onClick() }
            .padding(horizontal = 11.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, color = if (on) Fg else Fg2, fontSize = BODY, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal)
        Spacer(Modifier.width(6.dp))
        Text("$count", color = Fg3, fontSize = MICRO)
    }
}

@Composable
internal fun ActivityPage(model: AppModel) {
    var filter by remember { mutableStateOf(LogFilter.All) }
    val compact = LocalWidthClass.current == WidthClass.Compact
    val all = model.logs
    val shown = remember(all, filter) { all.filter { filter.match(it.level) }.asReversed() }

    Column(Modifier.fillMaxSize()) {
        PageHeader("Activity", "What the engine did, newest first")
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
                Text(if (all.isEmpty()) "Nothing has happened yet. Start monitoring to see launches and rejoins here." else "No entries match this filter.", color = Fg3, fontSize = BODY)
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

private fun levelName(level: String): String = when (level.trim().uppercase()) {
    "ERR" -> "Error"
    "WARN" -> "Warning"
    "ACT" -> "Action"
    "OK" -> "Done"
    else -> "Info"
}

@Composable
private fun LogRow(line: LogLine, compact: Boolean) {
    val color = levelColor(line.level)
    val level: @Composable (Modifier) -> Unit = { m ->
        StateLabel(levelName(line.level), color, if (color == Err || color == Warn) color else Fg2, m)
    }
    if (compact) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                level(Modifier.weight(1f))
                Text(line.at, color = Fg3, fontSize = META)
            }
            Spacer(Modifier.height(2.dp))
            Text(line.msg, color = Fg, fontSize = BODY)
        }
    } else {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 7.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Text(line.at, color = Fg3, fontSize = META, modifier = Modifier.width(78.dp))
            level(Modifier.width(88.dp))
            Text(line.msg, color = Fg, fontSize = META, modifier = Modifier.weight(1f))
        }
    }
}
