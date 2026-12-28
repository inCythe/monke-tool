package com.monke.tool

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.text.DateFormat
import java.util.Date

/** The settings as the build will see them: a clone, or what is wrong with it. */
private class Checked(set: CloneSet) {
    val jobs = set.clones.keys.associateWith { n -> runCatching { jobOf(n, optionsOf(set, n)) } }
    /** Wrong already without any clone's own options. */
    val defaults: String = runCatching { jobOf(1, set.defaults) }.exceptionOrNull()?.let(::words).orEmpty()
    /** Clones that get in each other's way. */
    val together: String =
        if (jobs.values.any { it.isFailure }) "" else runCatching { jobsOf(set) }.exceptionOrNull()?.let(::words).orEmpty()
    val ok = together.isEmpty() && jobs.values.all { it.isSuccess }
}

/** What the clones' packages are on this phone; null until that is known. */
@Composable
private fun takenBy(checked: Checked): Map<String, Taken>? {
    val pkgs = checked.jobs.values.mapNotNull { it.getOrNull()?.pkg }
    val found by produceState<Pair<List<String>, Map<String, Taken>>?>(null, pkgs, ClonerWork.running) {
        value = pkgs to withContext(Dispatchers.IO) { ClonerWork.taken(pkgs) }
    }
    return found?.takeIf { it.first == pkgs }?.second
}

@Composable
internal fun ClonerPage() {
    val work = ClonerWork
    LaunchedEffect(Unit) { work.refresh() }
    val checked = remember(work.set) { Checked(work.set) }
    val there = takenBy(checked)
    Column(Modifier.fillMaxSize()) {
        Head(checked, there)
        Spacer(Modifier.height(10.dp))
        if (LocalWidthClass.current == WidthClass.Expanded) {
            Row(Modifier.weight(1f)) {
                Column(Modifier.weight(0.41f).verticalScroll(rememberScrollState())) { Blocks(checked, there, inline = false) }
                Spacer(Modifier.width(12.dp))
                key(work.selected) {
                    Column(Modifier.weight(0.59f).verticalScroll(rememberScrollState())) {
                        Options(work.selected, checked)
                        Spacer(Modifier.height(16.dp))
                    }
                }
            }
        } else {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) { Blocks(checked, there, inline = true) }
        }
    }
}

// ---- top: what happens next, or now ----------------------------------------

@Composable
private fun Head(checked: Checked, there: Map<String, Taken>?) {
    val work = ClonerWork
    val n = work.set.clones.size
    val clones = if (n == 1) "1 clone" else "$n clones"
    val ready = checked.ok && work.source != null && work.checkError.isEmpty()
    val monitoring = AppModel.get(LocalContext.current).running
    val (armed, confirm) = rememberConfirm()
    PageHeader(
        when {
            work.running -> work.who.ifEmpty { "Building clones" }
            !checked.ok -> "Something needs a fix below"
            work.source == null -> "Choose an APK to clone"
            work.checkError.isNotEmpty() -> "Choose another APK"
            else -> "$clones ready to build"
        },
        if (work.running) (if (monitoring) "It goes on when you leave this page" else "Keep Monke open until this is done") else "Client Cloner. Saved APKs go to Download/Monke Clones",
    ) {
        if (work.running) {
            PrimaryButton(if (work.stopping) "Cancelling…" else "Cancel", Ico.X, danger = true, busy = work.stopping) { work.cancel() }
        } else {
            val sure = armed == "all"
            GroupButton(if (sure) "Replace clients?" else "Build and install", Ico.Copy, BODY, Modifier.width(160.dp).height(38.dp), if (sure) Err else Fg, enabled = ready && there != null, main = !sure) {
                if (there.orEmpty().values.none { it.client } || confirm("all")) work.build(install = true)
            }
            GroupButton("Only save APKs", Ico.Download, BODY, Modifier.width(150.dp).height(38.dp), enabled = ready) { work.build(install = false) }
        }
    }
    if (work.running) {
        Spacer(Modifier.height(8.dp))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f).height(4.dp).background(Surface4, RoundedCornerShape(2.dp))) {
                Box(Modifier.fillMaxWidth(work.share.coerceIn(0f, 1f)).fillMaxHeight().background(Accent, RoundedCornerShape(2.dp)))
            }
            Spacer(Modifier.width(10.dp))
            FitText("${work.step}, ${(work.share * 100).toInt()}%", Fg2, META)
        }
    } else if (work.problem.isNotEmpty()) {
        Spacer(Modifier.height(8.dp))
        Banner(Err, "No clone was made", work.problem)
    } else if (work.interrupted) {
        Spacer(Modifier.height(8.dp))
        Banner(Warn, "The last build was interrupted", "Android closed Monke before it was done. Build the missing clones again and keep Monke open.", "OK") { work.interrupted = false }
    }
    if (work.unsaved.isNotEmpty()) {
        Spacer(Modifier.height(6.dp))
        Text(work.unsaved, color = Err, fontSize = META)
    }
}

/** Everything but the options, which follow their clone when they are [inline]. */
@Composable
private fun Blocks(checked: Checked, there: Map<String, Taken>?, inline: Boolean) {
    Sources()
    Spacer(Modifier.height(14.dp))
    CloneList(checked, there, inline)
    Spacer(Modifier.height(14.dp))
    QuickSet()
    Spacer(Modifier.height(14.dp))
    SettingsFile()
    Spacer(Modifier.height(16.dp))
}

/** A title with one button at the right. */
@Composable
private fun Top(title: String, button: @Composable () -> Unit = {}) {
    Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) { Section(title) }
        button()
    }
}

// ---- the original ----------------------------------------------------------

@Composable
private fun Sources() {
    val work = ClonerWork
    Top("Original APK") {
        GroupButton("Refresh", Ico.Refresh, META, Modifier.width(96.dp).height(30.dp), enabled = !work.running, busy = work.looking) { work.refresh() }
    }
    ListCard {
        if (work.sources.isEmpty()) {
            Hint(
                when {
                    work.lookError.isNotEmpty() -> work.lookError
                    work.looking -> "Looking for APKs…"
                    else -> "No Roblox APK found. Install Roblox, or put its APK on this phone, then refresh."
                },
                if (work.lookError.isEmpty()) Fg3 else Err,
            )
        }
        work.sources.forEachIndexed { i, s ->
            if (i > 0) Divider()
            val on = s == work.source
            Row(
                Modifier.fillMaxWidth().background(if (on) Surface3 else Color.Transparent)
                    .selectable(on, enabled = !work.running, role = Role.RadioButton) { work.choose(s) }
                    .padding(horizontal = 12.dp, vertical = 7.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(if (s.app) Ico.Phone else Ico.Download, if (on) Accent else Fg3, 16.dp)
                Spacer(Modifier.width(10.dp))
                Column(Modifier.weight(1f)) {
                    FitText(if (s.app) "Installed Roblox" else s.path.substringAfterLast('/'), if (on) Fg else Fg2, BODY, fontWeight = FontWeight.SemiBold)
                    val version = s.version.ifEmpty { if (on) work.check?.info?.versionName.orEmpty() else "" }
                    val day = if (s.changed > 0) DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(s.changed * 1000)) else ""
                    FitText(listOf(if (s.split) "In several parts" else version, "${mb(s.bytes)} MB", day).filter { it.isNotEmpty() }.joinToString(", "), Fg3, MICRO)
                    FitText(if (s.app) s.pkg else s.path.substringBeforeLast('/').removePrefix("/storage/emulated/0/").removePrefix("/sdcard/"), Fg3, MICRO)
                }
                if (on) Icon(Ico.Check, Accent, 15.dp)
            }
        }
        if (work.source != null) {
            Divider()
            val c = work.check
            when {
                work.checkError.isNotEmpty() -> Hint("This APK can’t be used. ${work.checkError}", Err)
                c == null -> Hint("Checking the APK…")
                !c.info.pkg.startsWith("com.roblox.") -> Hint("This APK contains ${c.info.pkg}, not the original Roblox. Clones of it may not work.", Warn)
                else -> Hint("Contains ${c.info.pkg}")
            }
            if (c != null) when {
                c.sameHwid -> Hint("Clones keep the same HWID as this original.", Ok)
                else -> Hint("Clones get another HWID than this original, because it is not signed with the test key. They still share one HWID with each other.", Warn)
            }
        }
    }
}

/** One or more lines of explanation inside a card. */
@Composable
private fun Hint(text: String, color: Color = Fg3) =
    Text(text, color = color, fontSize = MICRO, modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp))

// ---- the clones ------------------------------------------------------------

@Composable
private fun CloneList(checked: Checked, there: Map<String, Taken>?, inline: Boolean) {
    val work = ClonerWork
    val numbers = work.set.clones.keys.toList()
    val accounts = AppModel.get(LocalContext.current).accounts
    val (armed, confirm) = rememberConfirm()
    Top("Clones") {
        GroupButton("Add clone", Ico.Plus, META, Modifier.width(104.dp).height(30.dp)) { work.add() }
    }
    if (checked.together.isNotEmpty()) {
        Text(checked.together, color = Err, fontSize = META, modifier = Modifier.padding(bottom = 6.dp))
    }
    ListCard {
        Item(0, "All clones", Ico.Grid, listOf("What holds for every clone below")) { Problem(checked.defaults) }
        if (inline && work.selected == 0) Column(Modifier.background(Ground).padding(8.dp)) { Options(0, checked) }
        numbers.forEach { n ->
            key(n) {
                Divider()
                val job = checked.jobs[n]?.getOrNull()
                val old = job?.let { there?.get(it.pkg) }
                val refused = if (job == null) "" else work.refusal(job.pkg, old)
                Item(
                    n, job?.label ?: "Clone ${cloneLetters(n)}", null,
                    if (job == null) emptyList() else listOf(job.pkg, "Folder ${job.folder ?: "$BASE_FOLDER (shared)"}"),
                    {
                        val ready = checked.ok && work.source != null && work.checkError.isEmpty() && !work.running
                        val sure = armed == "$n"
                        GroupButton(if (sure) "Replace?" else "Install", Ico.Copy, MICRO, Modifier.fillMaxWidth().height(24.dp), if (sure) Err else Fg, ready && there != null && refused.isEmpty(), start = true) {
                            if (old == null || confirm("$n")) work.build(install = true, only = n)
                        }
                        GroupButton("Save APK", Ico.Download, MICRO, Modifier.fillMaxWidth().height(24.dp), enabled = ready, start = true) { work.build(install = false, only = n) }
                        GroupButton("Remove", Ico.X, MICRO, Modifier.fillMaxWidth().height(24.dp), Err, enabled = numbers.size > 1, start = true) { work.remove(n) }
                    },
                ) {
                    Problem(checked.jobs[n]?.exceptionOrNull()?.let(::words).orEmpty())
                    Problem(refused)
                    val done = work.results[n]?.takeIf { it.job == job && it.text != refused }
                    if (done != null) {
                        StateText(done.text, if (done.tone == Tone.Idle) Fg3 else done.tone.color)
                        done.notes.forEach { StateText(it, Warn) }
                    }
                    if (old != null && refused.isEmpty()) {
                        val user = accounts.find { it.pkg == job.pkg }?.user
                        StateText("Installing replaces ${old.name} and closes it. ${user ?: "Its login"} stays${if (user == null) "" else " signed in"}.", Warn)
                    }
                    if (job?.lite == true && done == null) {
                        work.check?.liteGone?.takeIf { it > 0 }?.let { StateText("Smaller files: $it of its files are not in this version", Warn) }
                    }
                }
                if (inline && work.selected == n) Column(Modifier.background(Ground).padding(8.dp)) { Options(n, checked) }
            }
        }
    }
    Hint("Tap a clone for its options. Install and Save APK build only that one, Remove only takes it off this list. Each new clone asks for its own storage permission the first time you open it.")
}

@Composable
private fun Problem(text: String) {
    if (text.isNotEmpty()) StateText(text, Err)
}

@Composable
private fun StateText(text: String, color: Color) =
    Text(text, color = color, fontSize = MICRO, modifier = Modifier.padding(top = 3.dp))

/** A line of the list; the lit one's options are shown. */
@Composable
private fun Item(
    number: Int, title: String, icon: Ico?, lines: List<String>,
    buttons: (@Composable () -> Unit)? = null, below: @Composable () -> Unit,
) {
    val on = ClonerWork.selected == number
    Column(
        Modifier.fillMaxWidth().background(if (on) Surface3 else Color.Transparent)
            .selectable(on, role = Role.Tab) { ClonerWork.selected = number }
            .padding(horizontal = 12.dp, vertical = 7.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(26.dp).background(if (on) Surface4 else Ground, RoundedCornerShape(6.dp)), contentAlignment = Alignment.Center) {
                val color = if (on) Accent else Fg2
                if (icon != null) Icon(icon, color, 14.dp)
                else Box(Modifier.padding(horizontal = 3.dp)) { FitText(cloneLetters(number), color, BODY, fontWeight = FontWeight.Bold, fontFamily = Display) }
            }
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                FitText(title, Fg, BODY, fontWeight = FontWeight.SemiBold)
                lines.forEach { FitText(it, Fg3, MICRO) }
            }
            if (buttons != null) {
                Spacer(Modifier.width(8.dp))
                Column(Modifier.width(94.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) { buttons() }
            }
        }
        below()
    }
}

// ---- options ---------------------------------------------------------------

/** Every option of clone [number], or with 0 those for all clones. */
@Composable
private fun Options(number: Int, checked: Checked) {
    val work = ClonerWork
    val all = number == 0
    val o = if (all) work.set.defaults else work.set.clones[number] ?: return
    val job = checked.jobs[number]?.getOrNull()
    fun put(name: String, value: Any?) = work.edit(number) { if (value == null) it - name else it + (name to value) }

    /** Yes, no, or the same as all; for all clones "no" is what you get without saying so. */
    @Composable
    fun YesNo(name: String) = Choices(
        listOf("false" to "Off", "true" to "On"), if (all) (o[name] == true).toString() else o[name]?.toString(), !all,
    ) { v -> put(name, if (v == null || all && v == "false") null else v == "true") }

    @Composable
    fun Words(name: String, hint: String, clean: (String) -> String = { it }) = InlineField(
        o[name] as? String ?: "", hint, number = false, modifier = Modifier.fillMaxWidth(),
    ) { v -> put(name, clean(v).ifEmpty { null }) }

    Top(if (all) "Options for all clones" else "Options for clone ${cloneLetters(number)}")
    key(number, work.loads) {
        ListCard {
            Option("Window", "Regular fills the screen. Resizable lets Android show it in split screen. Floating has its own window with a title bar.") {
                Choices(
                    listOf("regular" to "Regular", "resizable" to "Resizable", "floating" to "Floating"),
                    windowOf(o) ?: if (all) "resizable" else null, !all,
                ) { v -> work.edit(number) { withWindow(it, v) } }
            }
            Divider()
            Option("Executor folder", "For the executor’s scripts and files. Clones with the same folder share them. Own gives a clone one for itself.") {
                Folder(o["folder"] as? String, all) { put("folder", it) }
            }
            Divider()
            Option("App name", "{} becomes the letter. ${if (all) "Empty: the usual name." else "Empty: same as all."}") {
                Words("label", if (all) "Astral [{}]" else job?.label ?: "Same as all")
            }
            Divider()
            Option("Package", "{} becomes the letter, and it needs a dot. ${if (all) "Empty: the usual one." else "Empty: same as all."}") {
                Words("package", if (all) (if (o["floating"] == true) "astral.float{}" else "astral.{}") else job?.pkg ?: "Same as all") { v -> v.filterNot(Char::isWhitespace) }
            }
            Divider()
            Option("Roblox icon", "On keeps Roblox’s icon. Off gives each clone the Astral icon with its number.") { YesNo("keep_icon") }
            Divider()
            Option("Smaller files", "Leaves out files that clients can do without. Not tested much.") { YesNo("lite") }
            Divider()
            Option("Target SDK", "The Android version the clone says it is made for. ${if (all) "Empty: unchanged." else "Empty: same as all."}") {
                val same = (work.set.defaults["target_sdk"] as? Int)?.toString()
                InlineField((o["target_sdk"] as? Int)?.toString() ?: "", if (all || same == null) "Unchanged" else same) { v ->
                    put("target_sdk", v.take(5).toIntOrNull())
                }
            }
        }
    }
}

@Composable
private fun Option(label: String, note: String, control: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 7.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, color = Fg, fontSize = BODY, modifier = Modifier.width(96.dp))
            Spacer(Modifier.width(8.dp))
            Box(Modifier.weight(1f)) { control() }
        }
        Spacer(Modifier.height(3.dp))
        Text(note, color = Fg3, fontSize = MICRO)
    }
}

/** Shared, own, or a name to type. */
@Composable
private fun Folder(value: String?, all: Boolean, put: (String?) -> Unit) {
    val word = value?.trim()?.lowercase()
    // Stays on while someone types "own" on the way to "owner".
    var naming by remember { mutableStateOf(word != null && word != "shared" && word != "own") }
    Column {
        Choices(
            listOf("shared" to "Shared", "own" to "Own", "named" to "Named"),
            if (naming) "named" else word ?: if (all) "shared" else null, !all,
        ) { v ->
            if (v != "named") put(v) else if (!naming) put("")
            naming = v == "named"
        }
        if (naming) {
            Spacer(Modifier.height(5.dp))
            InlineField(value.orEmpty(), "Name, such as Farm", number = false, modifier = Modifier.fillMaxWidth()) { put(it) }
        }
    }
}

/** Equal choices next to each other, the picked one lit. [same] adds "Same as all", which is null. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Choices(options: List<Pair<String, String>>, current: String?, same: Boolean, pick: (String?) -> Unit) {
    val every = (if (same) listOf<Pair<String?, String>>(null to "Same as all") else emptyList()) + options
    FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        every.forEach { (value, text) ->
            val on = current == value
            FitText(
                text, if (on) Fg else Fg2, META,
                fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                modifier = Modifier.clip(RoundedCornerShape(RADIUS_SM))
                    .background(if (on) Surface4 else Color.Transparent)
                    .selectable(on, role = Role.RadioButton) { pick(value) }
                    .padding(horizontal = 8.dp, vertical = 8.dp),
            )
        }
    }
}

// ---- whole sets ------------------------------------------------------------

@Composable
private fun QuickSet() {
    val work = ClonerWork
    var count by remember(work.loads) { mutableStateOf(work.set.clones.size.toString()) }
    var first by remember(work.loads) { mutableStateOf("A") }
    val pkg = work.set.defaults["package"] as? String
    val now = pkg?.takeIf { it.indexOf("{}") == it.length - 2 }?.removeSuffix("{}").orEmpty()
    var prefix by remember(now) { mutableStateOf(now) }
    var error by remember { mutableStateOf("") }
    val (armed, confirm) = rememberConfirm()
    Top("Quick set")
    Card(Modifier.fillMaxWidth(), padding = 12.dp) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            @Composable
            fun field(label: String, value: String, hint: String, number: Boolean, modifier: Modifier, set: (String) -> Unit) = Column(modifier) {
                FitText(label, Fg3, MICRO)
                Spacer(Modifier.height(3.dp))
                InlineField(value, hint, number, modifier = Modifier.fillMaxWidth()) { set(it); error = "" }
            }
            field("How many", count, "3", true, Modifier.weight(1f)) { count = it.take(3) }
            field("First letter", first, "A", false, Modifier.weight(1f)) { first = it.trim().uppercase().take(2) }
            field("Package starts with", prefix, "Usual", false, Modifier.weight(1.7f)) { v -> prefix = v.filterNot(Char::isWhitespace) }
        }
        if (error.isNotEmpty()) Text(error, color = Err, fontSize = MICRO, modifier = Modifier.padding(top = 5.dp))
        Spacer(Modifier.height(8.dp))
        val sure = armed == "set"
        GroupButton(if (sure) "Tap again to replace the list" else "Make this list", Ico.Grid, META, Modifier.fillMaxWidth().height(32.dp), if (sure) Err else Fg) {
            if (!confirm("set")) return@GroupButton
            error = runCatching {
                val o = work.set.defaults
                work.replace(quickSet(count.toIntOrNull() ?: 0, cloneNumber(first.ifEmpty { "A" }), prefix.ifEmpty { null }.takeIf { prefix != now }, if (prefix.isEmpty() && now.isNotEmpty()) o - "package" else o))
            }.exceptionOrNull()?.let(::words).orEmpty()
        }
        Spacer(Modifier.height(5.dp))
        if (prefix != now) Text("The packages change, so these clones are new apps next to the installed ones.", color = Warn, fontSize = MICRO)
        Text("Replaces the clones in the list. The options for all clones stay.", color = Fg3, fontSize = MICRO)
    }
}

@Composable
private fun SettingsFile() {
    val (armed, confirm) = rememberConfirm()
    Top("Settings file")
    Card(Modifier.fillMaxWidth(), padding = 12.dp) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val sure = armed == "load"
            GroupButton(if (sure) "Sure?" else "Load", Ico.Refresh, META, Modifier.weight(1f).height(32.dp), if (sure) Err else Fg) {
                if (confirm("load")) ClonerWork.loadFile()
            }
            GroupButton("Save", Ico.Download, META, Modifier.weight(1f).height(32.dp)) { ClonerWork.saveFile() }
        }
        Spacer(Modifier.height(5.dp))
        Text("Download/clones.json, the same file AppCloner uses on the PC. Changes here are kept in Monke without it.", color = Fg3, fontSize = MICRO)
    }
}
