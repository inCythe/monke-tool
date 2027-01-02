package com.monke.tool

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

// What else [ClonerWork.selected] can be, besides 0 for all clones and the number of one.
private const val ORIGINAL = -1
private const val QUICK_SET = -2

/** The settings as the build will see them: a clone, or what is wrong with it. */
private class Checked(set: CloneSet) {
    val jobs = set.clones.keys.associateWith { n -> runCatching { jobOf(n, optionsOf(set, n)) } }
    val wrong = jobs.filterValues { it.isFailure }.keys.toList()
    /** Wrong already without any clone's own options. */
    val defaults: String = runCatching { jobOf(1, set.defaults) }.exceptionOrNull()?.let(::words).orEmpty()
    /** Clones that get in each other's way. */
    val together: String =
        if (wrong.isNotEmpty() || jobs.isEmpty()) "" else runCatching { jobsOf(set) }.exceptionOrNull()?.let(::words).orEmpty()
    val ok = jobs.isNotEmpty() && together.isEmpty() && wrong.isEmpty()
}

/** What the clones' packages are on this phone; null until that is known. */
@Composable
private fun takenBy(checked: Checked): Map<String, Taken>? {
    val pkgs = checked.jobs.values.mapNotNull { it.getOrNull()?.pkg }
    var found by remember { mutableStateOf<Pair<List<String>, Map<String, Taken>>?>(null) }
    LaunchedEffect(pkgs, ClonerWork.running) {
        found = pkgs to withContext(Dispatchers.IO) { ClonerWork.taken(pkgs) }
    }
    return found?.takeIf { it.first == pkgs }?.second
}

/** An APK to clone is chosen and nothing is known against it. */
private fun sourceOk() = ClonerWork.source != null && ClonerWork.checkError.isEmpty()

@Composable
internal fun ClonerPage() {
    val work = ClonerWork
    LaunchedEffect(Unit) { work.refresh() }
    val checked = remember(work.set) { Checked(work.set) }
    val there = takenBy(checked)
    Column(Modifier.fillMaxSize()) {
        if (work.running) RunningHead() else ReadyHead(checked, there)
        Spacer(Modifier.height(10.dp))
        Box(Modifier.weight(1f)) {
            TwoPanes(232.dp, { CloneList(checked, there) }, shown = work.selected) {
                when (val n = work.selected) {
                    ORIGINAL -> Original()
                    QUICK_SET -> QuickSet()
                    else -> {
                        if (n == 0) AllHead(checked) else CloneHead(n, checked, there)
                        key(n, work.loads) { Options(n, checked) }
                    }
                }
            }
        }
    }
}

// ---- top: what happens next, or now ----------------------------------------

@Composable
private fun ReadyHead(checked: Checked, there: Map<String, Taken>?) {
    val work = ClonerWork
    val pkgs = checked.jobs.values.mapNotNull { it.getOrNull()?.pkg }.filter { work.refusal(it, there?.get(it)).isEmpty() }
    val replaced = pkgs.count { there?.containsKey(it) == true }
    val all = checked.jobs.size
    val ready = checked.ok && sourceOk()
    val (armed, confirm) = rememberConfirm()
    PageHeader(
        when {
            all == 0 -> "No clones in the list"
            checked.wrong.size == 1 -> "Clone ${cloneLetters(checked.wrong[0])} needs a fix"
            checked.wrong.isNotEmpty() -> "${checked.wrong.size} clones need a fix"
            !checked.ok -> "Two clones clash"
            work.source == null -> if (work.looking) "Looking for APKs…" else "Roblox not found"
            work.checkError.isNotEmpty() -> "Choose another APK"
            pkgs.size < all -> "${pkgs.size} of $all clones ready"
            else -> if (all == 1) "1 clone ready" else "$all clones ready"
        },
        if (work.source == null && !work.looking) "$ROBLOX is not installed. Install it or choose an APK."
        else if (all == 0) "Tap Add clone, or make several with Quick set" else "Saved APKs go to Download/Monke Clones",
    ) {
        GhostButton(if (armed == "remove-all") "Clear the whole list?" else "Remove All", Ico.X, enabled = all > 0) {
            if (confirm("remove-all")) work.removeAll()
        }
        GhostButton("Save APKs", Ico.Download, enabled = ready) { work.build(install = false) }
        if (checked.ok && !sourceOk() && work.selected != ORIGINAL) {
            PrimaryButton("Choose APK", Ico.Phone, danger = false, busy = false) { work.selected = ORIGINAL }
        } else {
            val sure = armed == "all"
            PrimaryButton(
                if (!sure) "Build and install ${pkgs.size.takeIf { it > 0 } ?: ""}".trim() else if (replaced == 1) "Replace 1 client?" else "Replace $replaced clients?",
                Ico.Copy, danger = sure, busy = false, Modifier.widthIn(min = 176.dp),
                enabled = ready && there != null && pkgs.isNotEmpty(),
            ) { if (replaced == 0 || confirm("all")) work.build(install = true) }
        }
    }
    if (work.problem.isNotEmpty()) {
        Spacer(Modifier.height(8.dp))
        Banner(Err, "No clone was made", work.problem)
    } else if (work.interrupted) {
        Spacer(Modifier.height(8.dp))
        Banner(Warn, "The last build was interrupted", "Android closed Monke. Build the missing clones again and keep Monke open.", "Got it") { work.interrupted = false }
    }
}

/** Stays above both panes, so a build is in sight whatever is chosen below. */
@Composable
private fun RunningHead() {
    val work = ClonerWork
    val monitoring = AppModel.get(LocalContext.current).running
    PageHeader(
        work.who.ifEmpty { "Building clones" },
        if (monitoring) "It goes on when you leave this page" else "Keep Monke open until this is done",
    ) {
        PrimaryButton(if (work.stopping) "Cancelling…" else "Cancel", Ico.X, danger = true, busy = work.stopping) { work.cancel() }
    }
    Spacer(Modifier.height(8.dp))
    Column(Modifier.fillMaxWidth().panel().padding(horizontal = 16.dp, vertical = 9.dp)) {
        Step()
        Spacer(Modifier.height(6.dp))
        // The share is read while drawing: a new one redraws only the bar.
        Box(
            Modifier.fillMaxWidth().height(5.dp).drawBehind {
                val r = CornerRadius(size.height / 2)
                drawRoundRect(Track, cornerRadius = r)
                drawRoundRect(AccentSoft, size = size.copy(width = size.width * work.share.coerceIn(0f, 1f)), cornerRadius = r)
            },
        )
    }
}

/** Its own function, so that progress redraws only this line. */
@Composable
private fun Step() {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) { FitText(ClonerWork.step, Fg, META, fontWeight = FontWeight.SemiBold) }
        Spacer(Modifier.width(10.dp))
        Text("${(ClonerWork.share * 100).toInt()}%", color = Fg2, fontSize = META, maxLines = 1)
    }
}

// ---- left: the clones and what makes them ----------------------------------

@Composable
private fun CloneList(checked: Checked, there: Map<String, Taken>?) {
    val work = ClonerWork
    val row = if (LocalWidthClass.current == WidthClass.Compact) Modifier else Modifier.fillMaxWidth()
    val (armed, confirm) = rememberConfirm()
    listOf(checked.together, work.unsaved).forEach { if (it.isNotEmpty()) Small(it, Err) }
    PaneRow(
        "All clones", work.selected == 0, row, Ico.Grid,
        if (checked.defaults.isEmpty()) "What every clone starts with" else "Needs a fix", if (checked.defaults.isEmpty()) Fg3 else Err,
    ) { work.selected = 0 }
    checked.jobs.keys.forEach { n -> key(n) { CloneRow(n, checked, there, row) } }
    GhostButton("Add clone", Ico.Plus, modifier = row) { work.add() }
    Divider()
    val (about, color) = sourceState()
    PaneRow("Original APK", work.selected == ORIGINAL, row, Ico.Phone, about, color) { work.selected = ORIGINAL }
    PaneRow("Quick set", work.selected == QUICK_SET, row, Ico.Copy, "Make a new list at once") { work.selected = QUICK_SET }
    Divider()
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(7.dp)) {
        val sure = armed == "load"
        GhostButton(if (sure) "Replace all?" else "Load", Ico.Refresh, if (sure) Err else Fg, modifier = Modifier.weight(1f)) {
            if (confirm("load")) work.loadFile()
        }
        GhostButton("Save", Ico.Download, modifier = Modifier.weight(1f)) { work.saveFile() }
    }
    val sure = armed == "reset"
    GhostButton(if (sure) "Reset the list?" else "Reset", Ico.Rotate, if (sure) Err else Fg, modifier = row) {
        if (confirm("reset")) work.replace(DEFAULT_CLONE_SET)
    }
}

@Composable
private fun Small(text: String, color: Color = Fg3) =
    Text(text, color = color, fontSize = MICRO, modifier = Modifier.padding(horizontal = 5.dp, vertical = 3.dp))

@Composable
private fun CloneRow(n: Int, checked: Checked, there: Map<String, Taken>?, modifier: Modifier) {
    val work = ClonerWork
    val job = checked.jobs[n]?.getOrNull()
    val refused = job?.let { work.refusal(it.pkg, there?.get(it.pkg)) }.orEmpty()
    val done = work.results[n]?.takeIf { it.job == job }
    val (second, color) = when {
        job == null -> "Needs a fix" to Err
        refused.isNotEmpty() -> "Can’t be installed" to Err
        done == null -> job.pkg to Fg3
        // The whole text is in the clone's pane, here it would shrink too much.
        done.tone == Tone.Bad -> "Didn’t work, tap to see why" to Err
        done.notes.isNotEmpty() -> "Done, tap to see a note" to Warn
        else -> done.text to done.tone.color
    }
    PaneRow("${cloneLetters(n)}   ${job?.label ?: "Clone"}", work.selected == n, modifier, second = second, secondColor = color) { work.selected = n }
}

/** The chosen APK in a few words, with their colour. */
private fun sourceState(): Pair<String, Color> {
    val work = ClonerWork
    val s = work.source
    val c = work.check
    return when {
        s == null && work.looking -> "Looking for APKs…" to Fg3
        s == null -> "Roblox not found" to Err
        work.checkError.isNotEmpty() -> "Can’t be used" to Err
        c == null -> "Checking…" to Fg3
        !isRoblox(c) -> "Not the original Roblox" to Warn
        !c.sameSigner -> "Source uses a different signing certificate" to Warn
        else -> "${c.info.versionName}, matching clone certificate" to Fg3
    }
}

private fun isRoblox(c: SourceCheck) = c.info.pkg == ROBLOX

// ---- right: the top of a pane ----------------------------------------------

/** What the pane is about and its buttons, then what there is to know about it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PaneHead(
    title: String, line: String, lineColor: Color = Fg3, notes: List<Pair<String, Color>> = emptyList(),
    buttons: (@Composable () -> Unit)? = null,
) {
    val narrow = narrow()
    Column(Modifier.fillMaxWidth().panel().padding(horizontal = 16.dp, vertical = 9.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                FitText(title, Fg, SUBTITLE, fontWeight = FontWeight.Bold)
                Text(line, color = lineColor, fontSize = META)
            }
            if (buttons != null && !narrow) {
                Spacer(Modifier.width(14.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) { buttons() }
            }
        }
        if (buttons != null && narrow) {
            FlowRow(Modifier.padding(top = 8.dp), Arrangement.spacedBy(7.dp), Arrangement.spacedBy(7.dp)) { buttons() }
        }
        notes.forEach { (text, color) -> Text(text, color = color, fontSize = META, modifier = Modifier.padding(top = 4.dp)) }
    }
    Spacer(Modifier.height(10.dp))
}

/** A button of [PaneHead]. Its width is fixed, so "Sure?" words move nothing. */
@Composable
private fun HeadButton(text: String, icon: Ico, width: Dp, color: Color = Fg, enabled: Boolean = true, busy: Boolean = false, onClick: () -> Unit) =
    GroupButton(text, icon, BODY, Modifier.size(width + 8.dp, 34.dp), color, enabled, busy, onClick = onClick)

@Composable
private fun AllHead(checked: Checked) = PaneHead(
    "All clones",
    checked.defaults.ifEmpty { "A clone’s own choice goes first. A new clone asks for storage permission when you first open it." },
    if (checked.defaults.isEmpty()) Fg3 else Err,
)

@Composable
private fun CloneHead(n: Int, checked: Checked, there: Map<String, Taken>?) {
    val work = ClonerWork
    val accounts = AppModel.get(LocalContext.current).accounts
    val (armed, confirm) = rememberConfirm()
    val job = checked.jobs[n]?.getOrNull()
    val old = job?.let { there?.get(it.pkg) }
    val refused = job?.let { work.refusal(it.pkg, old) }.orEmpty()
    val done = work.results[n]?.takeIf { it.job == job && it.text != refused }
    val notes = buildList {
        if (refused.isNotEmpty()) add(refused to Err)
        if (done != null) {
            add(done.text to done.tone.color)
            done.notes.forEach { add(it to Warn) }
        }
        if (old != null && refused.isEmpty()) {
            val user = accounts.find { it.pkg == job.pkg }?.user
            add("Installing replaces ${old.name} and closes it. ${if (user == null) "Its login stays." else "${shownText(user)} stays signed in."}" to Warn)
        }
    }
    PaneHead(
        job?.label ?: "Clone ${cloneLetters(n)}",
        if (job != null) "${job.pkg}, folder ${job.folder ?: "$BASE_FOLDER (shared)"}"
        else checked.jobs[n]?.exceptionOrNull()?.let(::words).orEmpty(),
        if (job != null) Fg3 else Err, notes,
    ) {
        val ready = checked.ok && sourceOk() && !work.running
        // The key holds the clone: another one's button must not be armed already.
        val sure = armed == "install $n"
        HeadButton(if (sure) "Replace?" else "Install", Ico.Copy, 100.dp, if (sure) Err else Fg, ready && there != null && refused.isEmpty()) {
            if (old == null || confirm("install $n")) work.build(install = true, only = n)
        }
        HeadButton("Save APK", Ico.Download, 106.dp, enabled = ready) { work.build(install = false, only = n) }
        HeadButton(if (armed == "remove $n") "Off the list?" else "Remove", Ico.X, 112.dp, Err) {
            if (confirm("remove $n")) work.remove(n)
        }
    }
}

// ---- right: options --------------------------------------------------------

private val WINDOWS = listOf("regular" to "Regular", "resizable" to "Resizable", "floating" to "Floating")
private val FOLDERS = listOf("shared" to "Shared", "own" to "Own", "named" to "Named")
private val ON_OFF = listOf("false" to "Off", "true" to "On")

/** What a folder option means: one of [FOLDERS]. */
private fun folderKind(value: String?): String? = when (val word = value?.trim()?.lowercase()) {
    null, "shared", "own" -> word
    else -> "named"
}

/** Every option of clone [number], or with 0 those for all clones. */
@Composable
private fun Options(number: Int, checked: Checked) {
    val work = ClonerWork
    val all = number == 0
    val shared = work.set.defaults
    val o = if (all) shared else work.set.clones[number] ?: return
    val job = checked.jobs[number]?.getOrNull()
    val stack = narrow()
    fun put(name: String, value: Any?) = work.edit(number) { if (value == null) it - name else it + (name to value) }

    /** On, off, or the same as all; for all clones "off" is what you get without saying so. */
    @Composable
    fun OnOff(name: String, label: String, note: String) = SettingRow(label, note, stack) {
        val usual = (shared[name] == true).toString()
        Choices(ON_OFF, if (all) usual else o[name]?.toString(), usual, all) { v ->
            put(name, if (v == null || all && v == "false") null else v == "true")
        }
    }

    /** A text that is the usual one, or the same as all, while it is empty. */
    @Composable
    fun Words(name: String, label: String, note: String, hint: String, clean: (String) -> String = { it }) =
        SettingRow(label, "$note. ${origin(all, name in o, "the usual one")}", stack) {
            InlineField(o[name] as? String ?: "", hint, number = false, modifier = if (stack) Modifier.fillMaxWidth() else Modifier.width(240.dp)) { v ->
                put(name, clean(v).ifEmpty { null })
            }
        }

    ListCard {
        SettingRow("Window", "Regular fills the screen, Resizable can go in split screen, Floating has its own title bar", stack) {
            val usual = windowOf(shared) ?: "resizable"
            Choices(WINDOWS, if (all) usual else windowOf(o), usual, all) { v -> work.edit(number) { withWindow(it, v) } }
        }
        Divider()
        Words("label", "App name", "{} becomes the letter", if (all) (if (o["floating"] == true) "Astral [{}]*" else "Astral [{}]") else job?.label ?: "Same as all")
        Divider()
        Words(
            "package", "Package", "{} becomes the letter, a dot is needed",
            if (all) (if (o["floating"] == true) "astral.float{}" else "astral.{}") else job?.pkg ?: "Same as all",
        ) { v -> v.filterNot(Char::isWhitespace) }
        Divider()
        OnOff("headless", "Native headless", "Skip visual jobs while hidden in Monke; opening requests normal rendering. Supported ARM64 engines only")
        Divider()
        OnOff("keep_icon", "Roblox icon", "Off gives each clone the Astral icon with its number")
        Divider()
        SettingRow("Executor folder", "Shared preserves the source app's external folder. Own/Named require a supported folder mapping", stack) {
            Folder(o["folder"] as? String, folderKind(shared["folder"] as? String) ?: "shared", all) { put("folder", it) }
        }
        Divider()
        SettingRow("Target SDK", "The Android version it says it is made for. ${origin(all, "target_sdk" in o, "unchanged")}", stack) {
            val usual = (shared["target_sdk"] as? Int)?.toString()
            InlineField((o["target_sdk"] as? Int)?.toString() ?: "", if (all || usual == null) "Unchanged" else usual) { v ->
                put("target_sdk", v.take(5).toIntOrNull())
            }
        }
    }
}

/** Where the value of a field comes from, and what it is when left empty. */
private fun origin(all: Boolean, own: Boolean, usual: String) = when {
    all -> "Empty: $usual"
    own -> "Only for this clone. Empty: same as all"
    else -> "Now the same as all"
}

/** [Segments] that for one clone begin with "Same as all", which is null, and say what that is. */
@Composable
private fun Choices(options: List<Pair<String, String>>, current: String?, usual: String, all: Boolean, pick: (String?) -> Unit) {
    val same = if (all) emptyList() else listOf<Pair<String?, String>>(null to "Same as all: ${options.first { it.first == usual }.second}")
    Segments(same + options, current, onPick = pick)
}

/** Shared, own, or a name to type. */
@Composable
private fun Folder(value: String?, usual: String, all: Boolean, put: (String?) -> Unit) {
    val kind = folderKind(value)
    // Stays on while someone types "own" on the way to "owner".
    var naming by remember { mutableStateOf(kind == "named") }
    Column(horizontalAlignment = if (narrow()) Alignment.Start else Alignment.End) {
        Choices(FOLDERS, if (naming) "named" else kind ?: if (all) usual else null, usual, all) { v ->
            if (v != "named") put(v) else if (!naming) put("")
            naming = v == "named"
        }
        if (naming) {
            Spacer(Modifier.height(6.dp))
            InlineField(value.orEmpty(), "Name, such as Farm", number = false, modifier = Modifier.width(240.dp)) { put(it) }
        }
    }
}

// ---- right: the original ---------------------------------------------------

@Composable
private fun Original() {
    val work = ClonerWork
    val c = work.check
    val notes = buildList {
        if (work.lookError.isNotEmpty()) add(work.lookError to Err)
        else if (work.source == null && !work.looking) add("$ROBLOX is not installed on this phone. Install Roblox and tap Refresh, or choose an APK from the list." to Err)
        if (work.checkError.isNotEmpty()) add("This APK can’t be used. ${work.checkError}" to Err)
        else if (work.source != null && c == null) add("Checking the APK…" to Fg3)
        if (c != null) {
            add(if (isRoblox(c)) "Contains ${c.info.pkg}" to Fg3 else "Contains ${c.info.pkg}, not the original Roblox. Clones of it may not work." to Warn)
            add(
                if (c.sameSigner) "The source and clones use the same signing certificate. App-specific device identity still needs testing." to Ok
                else "Clones use a different signing certificate. Android ID and other identity-dependent behavior may change; this does not guarantee any particular HWID." to Warn,
            )
        }
    }
    PaneHead("Original APK", "What the clones are made from", notes = notes) {
        HeadButton("Refresh", Ico.Refresh, 100.dp, enabled = !work.running, busy = work.looking) { work.refresh() }
    }
    if (work.sources.isNotEmpty()) {
        Column(Modifier.fillMaxWidth().panel().padding(9.dp), Arrangement.spacedBy(3.dp)) {
            work.sources.forEach { SourceRow(it) }
        }
    } else if (work.lookError.isEmpty()) {
        Card(Modifier.fillMaxWidth()) {
            Text(
                if (work.looking) "Looking for APKs…" else "No APK found. You can also put the Roblox APK in the Download folder and tap Refresh.",
                color = Fg2, fontSize = META,
            )
        }
    }
}

@Composable
private fun SourceRow(s: CloneSource) {
    val work = ClonerWork
    val on = s == work.source
    Row(
        Modifier.fillMaxWidth().alpha(if (work.running && !on) 0.38f else 1f).semantics { selected = on }
            .press(if (on) Chosen else Color.Transparent, enabled = !work.running, role = Role.RadioButton) { work.choose(s) }
            .padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(if (s.app) Ico.Phone else Ico.Download, if (on) AccentSoft else Fg3, 16.dp)
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            FitText(if (s.app) (if (s.pkg == ROBLOX) "Installed Roblox" else "Installed app") else s.path.substringAfterLast('/'), if (on) Fg else Fg2, BODY, fontWeight = FontWeight.SemiBold)
            val version = s.version.ifEmpty { if (on) work.check?.info?.versionName.orEmpty() else "" }
            val day = if (s.changed > 0) DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(s.changed * 1000)) else ""
            FitText(listOf(if (s.split) "In several parts" else version, "${mb(s.bytes)} MB", day).filter { it.isNotEmpty() }.joinToString(", "), Fg3, META)
            Text(if (s.app) s.pkg else s.path.substringBeforeLast('/').removePrefix("/storage/emulated/0/").removePrefix("/sdcard/"), color = Fg3, fontSize = MICRO)
        }
        if (on) Icon(Ico.Check, AccentSoft, 16.dp)
    }
}

// ---- right: a whole new list -----------------------------------------------

@Composable
private fun QuickSet() {
    val work = ClonerWork
    var count by remember(work.loads) { mutableStateOf(work.set.clones.size.coerceAtLeast(1).toString()) }
    var first by remember(work.loads) { mutableStateOf("A") }
    val pkg = work.set.defaults["package"] as? String
    val now = pkg?.takeIf { it.indexOf("{}") == it.length - 2 }?.removeSuffix("{}").orEmpty()
    var prefix by remember(now) { mutableStateOf(now) }
    var error by remember { mutableStateOf("") }
    val (armed, confirm) = rememberConfirm()
    val notes = buildList {
        if (error.isNotEmpty()) add(error to Err)
        if (prefix != now) add("Another package makes these clones new apps next to the installed ones." to Warn)
    }
    PaneHead("Quick set", "Replaces the clones in the list. The options for all clones stay.", notes = notes) {
        val sure = armed == "set"
        HeadButton(if (sure) "Replace the list?" else "Make this list", Ico.Grid, 150.dp, if (sure) Err else Fg) {
            if (!confirm("set")) return@HeadButton
            error = runCatching {
                val o = work.set.defaults
                work.replace(
                    quickSet(
                        count.toIntOrNull() ?: 0, cloneNumber(first.ifEmpty { "A" }), prefix.ifEmpty { null }.takeIf { prefix != now },
                        if (prefix.isEmpty() && now.isNotEmpty()) o - "package" else o,
                    ),
                )
            }.exceptionOrNull()?.let(::words).orEmpty()
        }
    }
    ListCard {
        SettingRow("How many clones") { InlineField(count, "3") { count = it.take(3); error = "" } }
        Divider()
        SettingRow("First letter", "The others follow in order, up to ZZ") {
            InlineField(first, "A", number = false) { first = it.trim().uppercase().take(2); error = "" }
        }
        Divider()
        SettingRow("Package starts with", "The letter comes after it. Empty: the usual one", narrow()) {
            InlineField(prefix, "Usual", number = false, modifier = Modifier.width(240.dp)) { v -> prefix = v.filterNot(Char::isWhitespace); error = "" }
        }
    }
}
