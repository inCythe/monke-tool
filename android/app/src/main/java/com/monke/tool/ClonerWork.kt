package com.monke.tool

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.BitmapFactory
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.CancellationException
import kotlin.math.abs

/** An APK to clone from, see [Native.cloneSources]. */
internal data class CloneSource(val app: Boolean, val path: String, val bytes: Long, val changed: Long, val version: String) {
    /** An installed app's package, from its folder's name. */
    val pkg: String get() = if (app) path.substringBeforeLast('/').substringAfterLast('/').substringBefore('-') else ""
    /** Several APKs, of which a clone can't be made. */
    val split: Boolean get() = app && version == "split"
    /** Finds it again later: an app's folder gets another name with every update. */
    val key: String get() = if (app) pkg else path
}

/** What the chosen APK turned out to be. */
internal class SourceCheck(val info: ApkInfo, val sameSigner: Boolean)

/** The installed app that has a clone's package. [client]: a Roblox client, which a clone may replace. */
internal class Taken(val name: String, val client: Boolean)

/** How it went for one clone, as it was then: with other options [job] is no longer its job. */
internal class CloneResult(val job: CloneJob, val text: String, val tone: Tone, val notes: List<String> = emptyList())

/**
 * The Client Cloner's state and work. It belongs to the process, not to the
 * page: a build goes on when the page or the activity is left.
 */
@SuppressLint("StaticFieldLeak") // the application's context
@OptIn(ExperimentalCoroutinesApi::class)
internal object ClonerWork {
    private const val PREF_SOURCE = "cloner_chosen"
    /** Finished clones and Monke itself, which are no originals. */
    private val OWN_FILES = Regex("/Monke Clones/|/monke-app[^/]*$")

    private lateinit var app: Context
    private val model get() = AppModel.get(app)
    private val dir get() = File(app.cacheDir, "cloner")
    private val saved get() = File(app.filesDir, "clones.json")
    /** There while a build runs, so that the next start knows when Android ended it. */
    private val mark get() = File(app.filesDir, "clones.building")

    /** Held while files in [dir] are in use. */
    private val files = Mutex()
    /** Writes the settings one after the other. */
    private val writer = Dispatchers.IO.limitedParallelism(1)

    var set by mutableStateOf(DEFAULT_CLONE_SET)
        private set
    /** Why the page's settings are not on the disk; "" when they are. */
    var unsaved by mutableStateOf("")
        private set
    /** Counts how often the whole set was replaced. */
    var loads by mutableIntStateOf(0)
        private set
    /** The clone whose options are shown, 0 = those of all clones. */
    var selected by mutableIntStateOf(0)

    var sources by mutableStateOf<List<CloneSource>>(emptyList())
        private set
    var looking by mutableStateOf(false)
        private set
    /** What [inspect] is at work on or waits for. */
    private var checking: CloneSource? = null
    /** Why the APKs could not be listed. */
    var lookError by mutableStateOf("")
        private set
    var source by mutableStateOf<CloneSource?>(null)
        private set
    /** About [source]; null while it is being read, or when [checkError] says why it can't be. */
    var check by mutableStateOf<SourceCheck?>(null)
        private set
    var checkError by mutableStateOf("")
        private set

    var running by mutableStateOf(false)
        private set
    var stopping by mutableStateOf(false)
        private set
    /** "Clone B, 2 of 3", and what is being done with it. */
    var who by mutableStateOf("")
        private set
    var step by mutableStateOf("")
        private set
    /** Of the whole run, 0 to 1. */
    var share by mutableFloatStateOf(0f)
        private set
    /** Why the last run could not even begin with its clones. */
    var problem by mutableStateOf("")
        private set
    /** Monke was ended in the middle of the last build. */
    var interrupted by mutableStateOf(false)
    val results = mutableStateMapOf<Int, CloneResult>()

    /** Once per process, on the main thread. */
    fun load(ctx: Context) {
        if (::app.isInitialized) return
        app = ctx.applicationContext
        set = runCatching { readCloneSet(saved.readText(), empty = true) }.getOrDefault(DEFAULT_CLONE_SET)
        interrupted = mark.exists()
        // What a crash in the middle of a build left behind.
        model.scope.launch(Dispatchers.IO) {
            files.withLock {
                dir.deleteRecursively()
                mark.delete()
            }
        }
    }

    // ---- settings ----------------------------------------------------------

    /** The options of clone [number], or of all with 0. */
    fun edit(number: Int, change: (CloneOptions) -> CloneOptions) {
        keep(
            if (number == 0) set.copy(defaults = change(set.defaults))
            else set.copy(clones = (set.clones + (number to change(set.clones[number].orEmpty()))).toSortedMap()),
        )
    }

    fun add() {
        val free = generateSequence(1) { it + 1 }.first { it !in set.clones }
        // ZZ is the last name there is.
        if (runCatching { cloneNumber(cloneLetters(free)) }.isFailure) return
        keep(set.copy(clones = (set.clones + (free to emptyMap())).toSortedMap()))
        selected = free
    }

    fun remove(number: Int) {
        keep(set.copy(clones = (set.clones - number).toSortedMap()))
        results.remove(number)
        if (selected == number) selected = 0
    }

    /** Only clone definitions/results; never uninstall an app or erase its data. */
    fun removeAll() {
        if (running) return
        keep(set.copy(clones = sortedMapOf()))
        results.clear()
        selected = 0
        loads++
    }

    /** Another set instead of this one. */
    fun replace(new: CloneSet) {
        keep(new)
        loads++
        selected = 0
        if (!running) results.clear()
    }

    private fun keep(new: CloneSet) {
        set = new
        model.scope.launch(writer) {
            // A half typed name could not be read again, so the last good set stays.
            unsaved = when {
                runCatching { if (new.clones.isEmpty()) jobOf(1, new.defaults) else jobsOf(new) }.isFailure -> "Not saved until this is fixed"
                else -> runCatching { write(new) }.exceptionOrNull()?.let { "Not saved. ${words(it)}" }.orEmpty()
            }
        }
    }

    private fun write(new: CloneSet) {
        val tmp = File(app.filesDir, "clones.tmp")
        tmp.writeText(writeCloneSet(new))
        if (!tmp.renameTo(saved)) throw CloneError("the settings could not be saved")
    }

    /** Takes over Download/clones.json. */
    fun loadFile() {
        model.scope.launch {
            val out = withContext(Dispatchers.IO) {
                runCatching {
                    val text = Native.readCloneSet()
                    if (text.startsWith("ERR ")) throw CloneError(text.removePrefix("ERR "))
                    readCloneSet(text)
                }
            }
            out.onSuccess {
                replace(it)
                model.toast("Loaded ${it.clones.size} clones from Download/clones.json")
            }.onFailure { model.toast("Load: ${words(it)}", error = true) }
        }
    }

    fun saveFile() {
        val now = set
        model.scope.launch {
            val err = withContext(writer) {
                runCatching {
                    jobsOf(now)
                    write(now)
                    Native.saveCloneSet(saved.path)
                }.getOrElse { words(it) }
            }
            if (err.isEmpty()) model.toast("Saved to Download/clones.json") else model.toast("Save: $err", error = true)
        }
    }

    // ---- the original ------------------------------------------------------

    /** Looks for APKs again. The chosen one stays chosen while it is there. */
    fun refresh() {
        if (looking || running) return
        looking = true
        model.scope.launch {
            val out = withContext(Dispatchers.IO) { runCatching { readSources(Native.cloneSources()) } }
            looking = false
            lookError = out.exceptionOrNull()?.let(::words).orEmpty()
            sources = out.getOrDefault(emptyList())
            if (running) return@launch
            val last = source?.key ?: prefs().getString(PREF_SOURCE, null)
            val pick = sources.find { it.key == last } ?: sources.find { it.app && it.pkg == ROBLOX }
            if (pick == null) {
                source = null
                check = null
                checkError = ""
            } else if (pick != source || check == null && pick != checking) {
                use(pick)
            }
        }
    }

    /** Only what the person chose is remembered. */
    fun choose(s: CloneSource) {
        if (running) return
        prefs().edit().putString(PREF_SOURCE, s.key).apply()
        use(s)
    }

    private fun use(s: CloneSource) {
        source = s
        check = null
        checkError = ""
        checking = s
        model.scope.launch {
            val out = withContext(Dispatchers.IO) { files.withLock { if (source == s) runCatching { inspect(s) } else null } }
            if (out == null || source != s) return@launch
            checking = null
            if (out.getOrNull()?.info?.pkg == app.packageName) {
                sources = sources - s
                source = null
                return@launch
            }
            check = out.getOrNull()
            checkError = out.exceptionOrNull()?.let(::words).orEmpty()
        }
    }

    private fun prefs() = app.getSharedPreferences(MonkeService.PREFS, Context.MODE_PRIVATE)

    private fun readSources(out: String): List<CloneSource> {
        if (out.startsWith("ERR")) throw CloneError(out.removePrefix("ERR").trim())
        return out.split('\u001e').filter { it.isNotBlank() }.mapNotNull { rec ->
            val f = rec.split('\u001f')
            if (f.size < 5) null
            else CloneSource(f[0].trim() == "app", f[1], f[2].trim().toLongOrNull() ?: 0, f[3].trim().toLongOrNull() ?: 0, f[4].trim())
        }.filterNot { !it.app && OWN_FILES.containsMatchIn(it.path) }
    }

    private fun parts() = loadCloneParts { app.assets.open("cloner/$it") }

    private fun inspect(s: CloneSource): SourceCheck {
        if (s.split) throw CloneError("this app is installed in several parts. Use a full APK file instead.")
        // Installed apps can be read as they are, files in Download only as root.
        val there = File(s.path)
        val apk = if (there.canRead()) there else copy(s, "check.apk")
        try {
            return ApkZip(apk).use { z ->
                if ("cloneSettings.json" in z.names) throw CloneError("Choose the original APK. This file already contains an App Cloner runtime.")
                val info = readApkInfo(z.read("AndroidManifest.xml"))
                if (info.pkg != ROBLOX) throw CloneError("Choose the original com.roblox.client APK instead of an existing clone")
                SourceCheck(info, sourceHasTestKey(apk))
            }
        } finally {
            if (apk != there) apk.delete()
        }
    }

    private fun copy(s: CloneSource, name: String): File {
        room(s.bytes, 1.1)
        dir.mkdirs()
        val to = File(dir, name)
        // Made here, so that it belongs to Monke although root fills it.
        to.delete()
        to.createNewFile()
        val err = Native.fetchApk(s.path, to.path)
        if (err.isNotEmpty() || to.length() == 0L) {
            to.delete()
            throw CloneError(err.ifEmpty { "the APK could not be copied" })
        }
        return to
    }

    /** Stops when there is not [times] the size of the original free. */
    private fun room(bytes: Long, times: Double) {
        val need = (bytes * times).toLong()
        val free = app.cacheDir.usableSpace
        if (free < need) throw CloneError("not enough free space: ${mb(need)} MB are needed, ${mb(free)} MB are free")
    }

    // ---- building ----------------------------------------------------------

    /** The installed apps among [pkgs]. Not for the main thread. */
    fun taken(pkgs: List<String>): Map<String, Taken> {
        val clients = runCatching { Native.installedClients() }.getOrDefault("").split(',').map { it.substringBefore('=') }.filter { it.isNotBlank() }
        val apps = app.packageManager
        return pkgs.mapNotNull { p ->
            // Without an answer about the clients the installer decides.
            runCatching { p to Taken(apps.getApplicationInfo(p, 0).loadLabel(apps).toString().trim(), clients.isEmpty() || p in clients) }.getOrNull()
        }.toMap()
    }

    /** Why a clone can't be installed as [pkg], or "". */
    fun refusal(pkg: String, there: Taken?): String = when {
        pkg == "com.roblox.client" || pkg == app.packageName -> "A clone can’t replace $pkg. Give it another package."
        there != null && !there.client -> "${there.name} already has this package and is no Roblox client. Give the clone another one."
        else -> ""
    }

    /** Builds every clone, or [only] this one, and installs it or saves the APK. */
    fun build(install: Boolean, only: Int? = null) {
        val from = source
        if (running || from == null || checkError.isNotEmpty()) return
        val jobs = try {
            jobsOf(set).filter { only == null || it.number == only }
        } catch (e: CloneError) {
            model.toast(words(e), error = true)
            return
        }
        running = true
        stopping = false
        problem = ""
        interrupted = false
        share = 0f
        who = ""
        step = if (check == null) "Checking the APK" else "Getting ready"
        if (only == null) results.clear() else results.remove(only)
        model.scope.launch(Dispatchers.IO) {
            try {
                files.withLock {
                    runCatching { mark.createNewFile() }
                    val there = if (install) taken(jobs.map { it.pkg }) else emptyMap()
                    val (no, yes) = jobs.partition { install && refusal(it.pkg, there[it.pkg]).isNotEmpty() }
                    no.forEach { results[it.number] = CloneResult(it, refusal(it.pkg, there[it.pkg]), Tone.Bad) }
                    if (yes.isNotEmpty()) run(from, yes, install)
                }
            } catch (_: CancellationException) {
                jobs.filter { it.number !in results }.forEach { results[it.number] = CloneResult(it, "Cancelled", Tone.Idle) }
            } catch (t: Throwable) {
                problem = words(t)
            } finally {
                runCatching { dir.deleteRecursively() }
            }
            if (install && jobs.any { results[it.number]?.tone == Tone.Ok }) {
                say("", "Adding the new clients to Monke", 1f)
                // A new client needs its own screen before it opens.
                runCatching { Screens.ensure(app) }
                val a = readAccounts()
                val o = readOthers()
                withContext(Dispatchers.Main) {
                    model.accounts = a
                    model.others = o
                }
            }
            runCatching { mark.delete() }
            withContext(Dispatchers.Main) {
                running = false
                stopping = false
                val good = jobs.count { results[it.number]?.tone == Tone.Ok }
                val word = if (install) "installed" else "saved in Download/Monke Clones"
                when {
                    problem.isNotEmpty() -> model.toast("Client Cloner: $problem", error = true)
                    jobs.any { results[it.number]?.tone == Tone.Bad } -> model.toast("$good of ${jobs.size} clones $word", error = true)
                    good == jobs.size -> model.toast("${if (good == 1) "Clone" else "$good clones"} $word")
                    else -> model.toast("Cancelled, $good of ${jobs.size} clones $word")
                }
            }
        }
    }

    /** Takes effect at the next point where it leaves nothing half done; an install is finished first. */
    fun cancel() {
        if (running) stopping = true
    }

    private fun goOn() {
        if (stopping) throw CancellationException()
    }

    private fun say(who: String, step: String, share: Float) {
        // Called for every few bytes: only what can be seen is worth a new picture.
        if (who != this.who) this.who = who
        if (step != this.step) this.step = step
        if (abs(share - this.share) >= 0.005f || share == 0f || share == 1f) this.share = share
    }

    private fun run(from: CloneSource, jobs: List<CloneJob>, install: Boolean) {
        goOn()
        dir.deleteRecursively()
        // The copy and the clone being made; an install adds two more copies and the unpacked libraries.
        room(from.bytes, if (install) 5.0 else 3.5)
        say("", "Copying the original", 0f)
        val src = copy(from, "source.apk")
        goOn()
        val parts = parts()
        val maker = if (jobs.all { it.keepIcon }) null else app.assets.open("cloner/astral.png").use { CloneIconMaker(BitmapFactory.decodeStream(it)) }
        jobs.forEachIndexed { i, job ->
            goOn()
            val name = "Clone ${cloneLetters(job.number)}, ${i + 1} of ${jobs.size}"
            val out = File(dir, "clone.apk")
            results[job.number] = try {
                room(src.length(), if (install) 4.0 else 2.5)
                var sameIcon = false
                val icons = CloneIcons { names, read, number ->
                    maker?.replacements(names, read, number).orEmpty().also { sameIcon = it.isEmpty() }
                }
                say(name, "Starting", i / jobs.size.toFloat())
                // Installing or saving takes the last tenth.
                buildClone(src, out, job, parts, icons, { s, x -> say(name, s, (i + x.coerceIn(0f, 1f) * 0.9f) / jobs.size) }, { stopping })
                goOn()
                say(name, if (install) "Installing" else "Saving", (i + 0.9f) / jobs.size)
                val err = if (install) Native.installClone(out.path, job.pkg) else Native.saveClone(out.path, job.file)
                if (err.isNotEmpty()) throw CloneError(err)
                CloneResult(
                    job, if (install) "Installed" else "Saved as ${job.file}.apk", Tone.Ok,
                    listOfNotNull(
                        "The icon stays the same, this version keeps it somewhere else".takeIf { sameIcon && !job.keepIcon },
                    ),
                )
            } catch (e: CancellationException) {
                throw e
            } catch (t: Throwable) {
                CloneResult(job, words(t), Tone.Bad)
            } finally {
                dir.listFiles()?.forEach { if (it != src) it.deleteRecursively() }
            }
        }
    }
}

internal fun mb(bytes: Long): Long = (bytes + 500_000) / 1_000_000

/** An error as a sentence for the user. */
internal fun words(t: Throwable): String = when (t) {
    is OutOfMemoryError -> "The phone ran out of memory. Close some clients and try again."
    is CloneError -> t.message.orEmpty().replaceFirstChar { it.uppercase() }
    else -> "Something went wrong: ${t.message ?: t.javaClass.simpleName}"
}
