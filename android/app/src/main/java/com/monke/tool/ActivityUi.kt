package com.monke.tool

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

private enum class LogFilter(val label: String, val match: (String) -> Boolean) {
    All("All", { true }),
    Actions("Actions", { it.startsWith("ACT", true) || it.startsWith("OK", true) }),
    Problems("Problems", { it.startsWith("WARN", true) || it.startsWith("ERR", true) }),
    Errors("Errors", { it.startsWith("ERR", true) }),
}

/** A line with a key that stays its own when lines are added or the oldest ones go. */
private class LogItem(val key: String, val line: LogLine)

private fun newestFirst(lines: List<LogLine>): List<LogItem> {
    val seen = HashMap<LogLine, Int>()
    return lines.map { l ->
        val n = seen.merge(l, 1, Int::plus)
        LogItem("$n|${l.at}|${l.level}|${l.msg}", l)
    }.asReversed()
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ActivityPage(model: AppModel) {
    val ctx = LocalContext.current
    var filter by rememberSaveable { mutableStateOf(LogFilter.All) }
    var words by rememberSaveable { mutableStateOf("") }
    val (armed, confirm) = rememberConfirm()
    val hide = Style.skin.hideNames
    val all = remember(model.logs, hide, model.clients) { if (hide) model.logs.map { it.copy(msg = shownText(it.msg)) } else model.logs }
    val shown = remember(all, filter, words) { newestFirst(all.filter { filter.match(it.level) && it.msg.contains(words.trim(), ignoreCase = true) }) }
    val choices = remember(all) { LogFilter.entries.map { f -> f to "${f.label} ${all.count { f.match(it.level) }}" } }

    Column(Modifier.fillMaxSize().padding(bottom = 12.dp)) {
        PageHeader("Activity", "Newest first. Times count from when Monke started.") {
            InlineField(words, "Search", number = false, modifier = Modifier.width(130.dp)) { words = it }
            Segments(choices, filter) { filter = it }
        }
        Spacer(Modifier.height(8.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            GhostButton(if (model.savingLogs) "Saving…" else "Save Roblox logs", Ico.Download, busy = model.savingLogs, enabled = model.clients.isNotEmpty()) {
                model.saveLogs(model.clients)
            }
            GhostButton(
                if (model.clearingLogs) "Clearing…" else if (armed == "roblox") "Sure?" else "Clear Roblox logs", Ico.Trash, if (armed == "roblox") Err else Fg,
                busy = model.clearingLogs, enabled = model.clients.isNotEmpty() && !model.savingLogs,
            ) { if (confirm("roblox")) model.clearLogs(model.clients) }
            GhostButton(if (armed == "activity") "Sure?" else "Clear Activity", Ico.Trash, if (armed == "activity") Err else Fg, enabled = all.isNotEmpty()) {
                if (confirm("activity")) model.clearActivity()
            }
            GhostButton("Copy", Ico.Copy, enabled = shown.isNotEmpty()) {
                val text = shown.asReversed().joinToString("\n") { "${it.line.at}  ${levelName(it.line.level)}  ${it.line.msg}" }
                val done = runCatching { ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Monke", text)) }.isSuccess
                if (done) model.toast("${shown.size} ${if (shown.size == 1) "line" else "lines"} copied") else model.toast("The phone did not let Monke copy", error = true)
            }
        }
        Spacer(Modifier.height(10.dp))
        if (shown.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text(
                    if (all.isEmpty()) "Nothing has happened yet. Start monitoring to see launches, rejoins and problems here."
                    else if (words.isNotBlank()) "No line has “${words.trim()}” in it."
                    else "Nothing of this kind yet. Choose All to see every line.",
                    color = Fg2, fontSize = BODY,
                )
            }
        } else {
            // Another filter starts at its newest line.
            key(filter) { LogList(shown, Modifier.weight(1f, fill = false)) }
        }
    }
}

@Composable
private fun LogList(items: List<LogItem>, modifier: Modifier) {
    val compact = LocalWidthClass.current == WidthClass.Compact
    val list = rememberLazyListState()
    // At the top new lines push the others down; further down the text being read stays in place.
    SideEffect {
        if (list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0) list.requestScrollToItem(0)
    }
    LazyColumn(modifier.fillMaxWidth().panel(), list) {
        itemsIndexed(items, key = { _, item -> item.key }) { i, item ->
            Column {
                if (i > 0) Divider()
                LogRow(item.line, compact)
            }
        }
    }
}

private fun levelName(level: String): String = when (level.uppercase()) {
    "ERR" -> "Error"
    "WARN" -> "Warning"
    "ACT" -> "Action"
    "OK" -> "Done"
    else -> "Info"
}

@Composable
private fun LogRow(line: LogLine, compact: Boolean) {
    val color = levelColor(line.level)
    if (compact) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                StateLabel(levelName(line.level), color, color, Modifier.weight(1f))
                Text(line.at, color = Fg3, fontSize = META)
            }
            Spacer(Modifier.height(2.dp))
            Text(line.msg, color = Fg, fontSize = BODY)
        }
    } else {
        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 7.dp)) {
            FitText(line.at, Fg3, META, Modifier.width(78.dp))
            StateLabel(levelName(line.level), color, color, Modifier.width(88.dp))
            Text(line.msg, color = Fg, fontSize = META, modifier = Modifier.weight(1f))
        }
    }
}
