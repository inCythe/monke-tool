package com.monke.tool

import java.security.MessageDigest
import java.util.zip.Adler32

/*
 * Gives a clone's executor files a folder of their own: `Arceus X [name]` in place of `Arceus X`.
 * The phone's version of AppCloner's `folders.py`; the result must be the same byte for byte.
 *
 * The file functions of Arceus (JNIFunctions.File_...) put the text "Arceus X" behind the phone's
 * storage folder. In a separate clone they use another text. One function, File_getArceusFolder(),
 * gets the folder from Arceus's packed native code instead, so there the text is replaced in what
 * comes in. That takes more room than the function has. It trades places with
 * getInternalStorageDirectoryPath(), which is longer than it needs to be.
 *
 * Adding a text would renumber all texts in the file, so the tag "ArceusOverlay", only used for a
 * line in the log, is given up for it. Texts must stay in order, which is why every folder name
 * starts with "Arceus X ".
 */

internal const val BASE_FOLDER = "Arceus X"
private const val SPARE = "ArceusOverlay"
private const val OWNER = "Lcom/axjava/JNIFunctions;"
private const val ROOT = "getInternalStorageDirectoryPath"
private const val NATIVE = "File_getArceusFolder"
private const val STRING = "Ljava/lang/String;"
private const val FILE = "Ljava/io/File;"
private const val CONTEXT = "Landroid/content/Context;"
private const val CHARS = "Ljava/lang/CharSequence;"
private const val MAP_STRING_DATA = 0x2002

// Lite: Roblox has a way to load settings of one's own, but skips it in the version people get.
private const val LITE_ACTIVITY = "Lcom/roblox/client/startup/MainGameActivity;"
private const val LITE_FILE = "/data/local/tmp/ClientAppSettings.json"
private const val LITE_FAILED = "Failed to read external JSON"
/** Only used to print a purchase. Its place in the sorted list is one where the settings fit. */
private const val LITE_SPARE = "{ providerProductId: "

/** All on Roblox's list of settings a player may change (devforum 3966569, read 2026-12-29). */
internal const val LITE_SETTINGS = "{\"DFIntDebugFRMQualityLevelOverride\":\"1\"," +
    "\"FIntDebugForceMSAASamples\":\"1\"," +
    "\"DFFlagDebugPauseVoxelizer\":\"True\"," +
    "\"FFlagDebugSkyGray\":\"True\"," +
    "\"FIntFRMMaxGrassDistance\":\"0\"," +
    "\"FIntFRMMinGrassDistance\":\"0\"," +
    "\"DFIntCSGLevelOfDetailSwitchingDistance\":\"0\"," +
    "\"DFIntCSGLevelOfDetailSwitchingDistanceL12\":\"0\"," +
    "\"DFIntCSGLevelOfDetailSwitchingDistanceL23\":\"0\"," +
    "\"DFIntCSGLevelOfDetailSwitchingDistanceL34\":\"0\"}"

private val FOLDER_NAME = Regex("[A-Za-z0-9](?:[A-Za-z0-9 ._-]{0,38}[A-Za-z0-9_-])?")
private val CODE_FILE = Regex("classes[0-9]*\\.dex")

/** The folder of a clone or group. The asterisk marks the own folder of a floating clone. */
internal fun folderName(name: String, floating: Boolean = false): String {
    if (!FOLDER_NAME.matches(name)) {
        throw CloneError("not a usable folder name: '$name' (letters, digits, spaces, . _ -; at most 40)")
    }
    return "$BASE_FOLDER [$name]" + if (floating) "*" else ""
}

/** The changed code file of an APK with these files, as file name to contents. */
internal fun folderReplacements(names: List<String>, read: (String) -> ByteArray, target: String): Map<String, ByteArray> {
    var found: Pair<String, ByteArray>? = null
    for (name in names) {
        if (!CODE_FILE.matches(name)) continue
        val data = read(name)
        if (!data.has(ROOT.ascii() + 0) || !data.has(OWNER.ascii() + 0)) continue
        if (!checked { isDex(data) && Dex(data).look(OWNER, ROOT, STRING, CONTEXT) >= 0 }) continue
        if (found != null) throw CloneError(OTHER_WAY)
        found = name to data
    }
    val (name, data) = found ?: throw CloneError(OTHER_WAY)
    return mapOf(name to patchFolder(data, target))
}

/** The changed code file of a clone that always starts with [LITE_SETTINGS], as file name to contents. */
internal fun liteReplacements(names: List<String>, read: (String) -> ByteArray): Map<String, ByteArray> {
    val found = names.filter { CODE_FILE.matches(it) }.map { it to read(it) }.filter { (_, data) -> data.has(LITE_FILE.ascii() + 0) }
    val (name, data) = found.singleOrNull() ?: throw CloneError(NO_LITE)
    return mapOf(name to checked {
        if (!isDex(data)) throw CloneError("unknown code format")
        Dex(data).lite(LITE_SETTINGS)
    })
}

private const val NO_LITE = "Lite doesn't work with this version of Roblox, turn it off to make the clone"
private const val OTHER_WAY = "this version finds its folder in another way"

/** Returns the code file with all executor files in this folder, made by [folderName]. */
internal fun patchFolder(dex: ByteArray, target: String): ByteArray = checked {
    if (!isDex(dex)) throw CloneError("unknown code format")
    Dex(dex).patch(target)
}

/** Every place in a [Dex] comes from the file itself, so a damaged one leads outside it. */
private inline fun <T> checked(work: () -> T): T = try {
    work()
} catch (_: IndexOutOfBoundsException) {
    damaged()
}

private fun damaged(): Nothing = throw CloneError("the code in this APK is damaged")

private fun isDex(b: ByteArray): Boolean {
    if (b.size < 8) return false
    val head = String(b, 0, 8, Charsets.ISO_8859_1)
    return head in setOf("dex\n035\u0000", "dex\n036\u0000", "dex\n037\u0000", "dex\n038\u0000", "dex\n039\u0000", "dex\n040\u0000")
}

private fun String.ascii() = toByteArray(Charsets.UTF_8)

private fun ByteArray.has(part: ByteArray): Boolean = (0..size - part.size).any { hasAt(it, part) }

private fun ByteArray.hasAt(at: Int, part: ByteArray): Boolean {
    if (at > size - part.size) return false
    for (i in part.indices) if (this[at + i] != part[i]) return false
    return true
}

/** How many 16-bit units each instruction takes. */
private fun width(op: Int): Int = when (op) {
    0x02, 0x05, 0x08 -> 2
    0x03, 0x06, 0x09, 0x14, 0x17, 0x1B, in 0x24..0x26, in 0x2A..0x2C, in 0x6E..0x72, in 0x74..0x78, 0xFC, 0xFD -> 3
    0xFA, 0xFB -> 4
    0x18 -> 5
    in 0x00..0x12, 0x1D, 0x1E, 0x21, 0x27, 0x28, in 0x7B..0x8F, in 0xB0..0xCF -> 1
    else -> 2
}

/** One method's code, and the place in the class that says where it is. */
private class Code(val at: Int, val from: Int, val to: Int)

private class MapRow(val kind: Int, val unused: Int, val size: Int, val at: Int)

/** An Android code file. Its texts are compared where they are, as there are tens of thousands. */
private class Dex(private var b: ByteArray) {
    private val mapOff = u32(52)
    private val texts = u32(56)
    private val textOff = u32(60)
    private val types = u32(64)
    private val typeOff = u32(68)
    private val protoOff = u32(76)
    private val methodCount = u32(88)
    private val methodOff = u32(92)
    private val classes = u32(96)
    private val classOff = u32(100)

    /** Parts of a damaged file can lie over each other; reading them all again and again would take forever. */
    private var budget = 4L * b.size

    private fun spend(n: Int) {
        budget -= n
        if (budget < 0) damaged()
    }

    private fun u8(at: Int) = b[at].toInt() and 0xFF
    private fun u16(at: Int) = u8(at) or (u8(at + 1) shl 8)
    private fun u32(at: Int): Int {
        val v = u16(at) or (u16(at + 2) shl 16)
        return if (v < 0) damaged() else v
    }

    private fun put16(at: Int, v: Int) {
        b[at] = v.toByte()
        b[at + 1] = (v shr 8).toByte()
    }

    private fun put32(at: Int, v: Int) {
        put16(at, v)
        put16(at + 2, v ushr 16)
    }

    /** Where the last [uleb] ended. */
    private var next = 0

    private fun uleb(from: Int): Int {
        var value = 0
        var at = from
        for (shift in 0..28 step 7) {
            val c = u8(at++)
            value = value or ((c and 0x7F) shl shift)
            if (c < 0x80) {
                next = at
                return if (value < 0) damaged() else value
            }
        }
        damaged()
    }

    private fun textPlace(i: Int): Int = if (i < texts) u32(textOff + 4 * i) else damaged()

    /** Where the letters of text [i] start; they end with a 0. */
    private fun letters(i: Int): Int {
        uleb(textPlace(i))
        return next
    }

    private fun end(start: Int): Int {
        var at = start
        while (b[at] != 0.toByte()) at++
        return at
    }

    private fun isText(i: Int, want: ByteArray): Boolean {
        val at = letters(i)
        return b.hasAt(at, want) && b[at + want.size] == 0.toByte()
    }

    private fun isType(i: Int, want: ByteArray) = isText(u32(typeOff + 4 * i), want)

    /** Text [i] against [other], as the file sorts them: below 0 when it comes first. */
    private fun compare(i: Int, other: ByteArray): Int {
        val at = letters(i)
        for (k in other.indices) {
            val c = u8(at + k)
            if (c == 0) return -1
            val d = c - (other[k].toInt() and 0xFF)
            if (d != 0) return d
        }
        return u8(at + other.size)
    }

    private fun methodText(i: Int) = u32(methodOff + 8 * i + 4)

    /** The number of a method with this return type and these parameters, -1 when there is none. */
    fun look(owner: String, name: String, returns: String, vararg args: String): Int {
        val (o, n, r) = listOf(owner.ascii(), name.ascii(), returns.ascii())
        val a = args.map { it.ascii() }
        return (0 until methodCount).firstOrNull { i ->
            val at = methodOff + 8 * i
            isText(methodText(i), n) && isType(u16(at), o) && run {
                val proto = protoOff + 12 * u16(at + 2)
                val list = u32(proto + 8)
                isType(u32(proto + 4), r) && (if (list == 0) 0 else u32(list)) == a.size &&
                    a.indices.all { isType(u16(list + 4 + 2 * it), a[it]) }
            }
        } ?: -1
    }

    private fun find(owner: String, name: String, returns: String, vararg args: String): Int {
        val i = look(owner, name, returns, *args)
        return if (i >= 0) i else throw CloneError("$name is not there")
    }

    private fun findType(name: String): Int {
        val want = name.ascii()
        return (0 until types).firstOrNull { isType(it, want) } ?: throw CloneError("$name is not there")
    }

    /** The methods with code of one class, by their number. */
    private fun methods(owner: String): Map<Int, Code> {
        val want = owner.ascii()
        for (c in 0 until classes) {
            val place = classOff + 32 * c
            val data = u32(place + 24)
            if (data == 0 || !isType(u32(place), want)) continue
            return methodsAt(data)
        }
        throw CloneError("$owner is not there")
    }

    private fun methodsAt(data: Int): Map<Int, Code> {
        next = data
        val counts = List(4) { uleb(next) }
        for (n in counts.take(2)) repeat(n) {
            uleb(next)
            uleb(next)
        }
        val out = LinkedHashMap<Int, Code>()
        for (n in counts.drop(2)) {
            var index = 0
            repeat(n) {
                index += uleb(next)
                if (index !in 0 until methodCount) damaged()
                uleb(next)
                val from = next
                val code = uleb(from)
                if (code != 0) out[index] = Code(code, from, next)
            }
        }
        return out
    }

    /** Calls [each] with the place and opcode of each instruction. */
    private inline fun steps(code: Int, each: (Int, Int) -> Unit) {
        var at = code + 16
        val end = at + 2L * u32(code + 12)
        while (at < end) {
            val op = u8(at)
            if (op == 0 && u8(at + 1) != 0) return // tables behind the code
            each(at, op)
            spend(2 * width(op))
            at += 2 * width(op)
        }
    }

    /** Two methods of the same class trade the places of their code. */
    private fun swap(one: Code, two: Code) {
        if (one.to - one.from != two.to - two.from) throw CloneError("the storage functions can't trade places")
        for (i in 0 until one.to - one.from) {
            val kept = b[one.from + i]
            b[one.from + i] = b[two.from + i]
            b[two.from + i] = kept
        }
    }

    /** Replaces the code at this place. What is left over does nothing. */
    private fun write(code: Int, registers: Int, ins: Int, outs: Int, vararg units: Int) {
        val size = u32(code + 12)
        if (u16(code + 6) != 0 || units.size > size) throw CloneError("the storage functions have changed")
        if (size > (b.size - code - 16) / 2) damaged()
        put16(code, registers)
        put16(code + 2, ins)
        put16(code + 4, outs)
        put32(code + 8, 0) // no line numbers
        for (i in 0 until size) put16(code + 16 + 2 * i, units.getOrElse(i) { 0 })
    }

    fun patch(target: String): ByteArray {
        val base = BASE_FOLDER.ascii()
        val inside = "$BASE_FOLDER/".ascii()
        val spare = SPARE.ascii()
        var old = -1
        var new = -1
        var spares = 0
        var otherWay = false
        for (i in 0 until texts) {
            val from = letters(i)
            val to = end(from)
            spend(to - from + 1)
            if (old < 0 && isText(i, base)) old = i
            if (isText(i, spare) && spares++ == 0) new = i
            if (!otherWay) otherWay = (from..to - inside.size).any { b.hasAt(it, inside) }
        }
        if (old < 0 || otherWay) throw CloneError("Arceus names its folder in another way")
        if (spares != 1) throw CloneError("there is no text to use for the folder name")

        val root = find(OWNER, ROOT, STRING, CONTEXT)
        val native = find(OWNER, NATIVE, STRING, CONTEXT, STRING)
        val storage = find("Landroid/os/Environment;", "getExternalStorageDirectory", FILE)
        val make = find(FILE, "<init>", "V", STRING, STRING)
        val dirs = find(FILE, "mkdirs", "Z")
        val path = find(FILE, "getAbsolutePath", STRING)
        val replace = find(STRING, "replace", STRING, CHARS, CHARS)
        val file = findType(FILE)
        if (listOf(root, native, storage, make, dirs, path, replace, old, new, file).any { it > 0xFFFF }) {
            throw CloneError("too many names for the new code")
        }

        val methods = methods(OWNER)
        val rootCode = methods[root]
        val nativeCode = methods[native]
        if (rootCode == null || nativeCode == null) throw CloneError("the storage functions have no code")

        val changes = ArrayList<Int>()
        val fileText = "File_".ascii()
        for ((m, code) in methods) {
            var uses = 0
            var changed = 0
            steps(code.at) { at, op ->
                if (op == 0x71 || op == 0x77) {
                    if (u16(at + 2) == root) uses++
                } else if (op == 0x1A && u16(at + 2) == old && b.hasAt(letters(methodText(m)), fileText)) {
                    changes += at + 2
                    changed++
                }
            }
            // Every function that starts from the storage must use the new text, or it would still share.
            if (uses != changed && m != native) {
                val from = letters(methodText(m))
                throw CloneError("${String(b, from, end(from) - from, Charsets.UTF_8)} finds its folder in another way")
            }
        }

        rename(new, target.ascii())
        for (at in changes) put16(at, new)
        swap(rootCode, nativeCode)
        write(nativeCode.at, 2, 1, 1,
            0x0071, storage, 0x0000,    // invoke-static getExternalStorageDirectory()
            0x000C,                     // move-result-object v0
            0x106E, path, 0x0000,       // invoke-virtual {v0}, getAbsolutePath()
            0x000C,                     // move-result-object v0
            0x0011)                     // return-object v0
        write(rootCode.at, 5, 2, 3,     // v3 = context, v4 = folder from the native code
            0x1071, root, 0x0003,       // invoke-static {v3}, getInternalStorageDirectoryPath()
            0x000C,                     // move-result-object v0
            0x011A, old,                // const-string v1, "Arceus X"
            0x021A, new,                // const-string v2, "Arceus X [name]"
            0x306E, replace, 0x0214,    // invoke-virtual {v4, v1, v2}, replace()
            0x010C,                     // move-result-object v1
            0x0222, file,               // new-instance v2, File
            0x3070, make, 0x0102,       // invoke-direct {v2, v0, v1}, File(String, String)
            0x106E, dirs, 0x0002,       // invoke-virtual {v2}, mkdirs()
            0x106E, path, 0x0002,       // invoke-virtual {v2}, getAbsolutePath()
            0x000C,                     // move-result-object v0
            0x0011)                     // return-object v0
        return pack()
    }

    /**
     * Makes the client start with [settings]. Roblox's reader of [LITE_FILE] returns them instead of
     * looking for that file, and the start no longer skips what it does with them: it hands them to
     * the engine. The check that is skipped answers "no" for every player; it is left as it is,
     * because it also switches on pages for Roblox's own people.
     */
    fun lite(settings: String): ByteArray {
        fun number(text: String): Int {
            val want = text.ascii()
            return (0 until texts).singleOrNull { isText(it, want) }?.takeIf { it <= 0xFFFF } ?: throw CloneError(NO_LITE)
        }
        val file = number(LITE_FILE)
        val failed = number(LITE_FAILED)
        val spare = number(LITE_SPARE)

        var owner = -1
        var reader = -1
        var readerCode: Code? = null
        for (c in 0 until classes) {
            val data = u32(classOff + 32 * c + 24)
            if (data == 0) continue
            var hasFile = false
            var found = -1
            val methods = methodsAt(data)
            for ((m, code) in methods) steps(code.at) { at, op ->
                if (op == 0x1A && u16(at + 2) == file) hasFile = true
                if (op == 0x1A && u16(at + 2) == failed) found = m
            }
            if (!hasFile || found < 0) continue
            if (reader >= 0) throw CloneError(NO_LITE)
            owner = u32(classOff + 32 * c)
            reader = found
            readerCode = methods[found]
        }
        val code = readerCode ?: throw CloneError(NO_LITE)
        val proto = protoOff + 12 * u16(methodOff + 8 * reader + 2)
        if (!isType(u32(proto + 4), STRING.ascii()) || u32(proto + 8) != 0) throw CloneError(NO_LITE)

        // if (check()) engine.use(Reader(context).read()): the jump around it goes.
        var skip = -1
        for (start in methods(LITE_ACTIVITY).values) {
            var last = -1
            var before = -1
            var jump = -1
            steps(start.at) { at, op ->
                if (op == 0x22 && u16(at + 2) == owner && last >= 0 && u8(last) == 0x38 && before >= 0 && u8(before) == 0x0A) jump = last
                if ((op == 0x6E || op == 0x74) && u16(at + 2) == reader) {
                    if (jump < 0 || skip >= 0) throw CloneError(NO_LITE)
                    skip = jump
                }
                before = last
                last = at
            }
        }
        if (skip < 0) throw CloneError(NO_LITE)

        // The first return is the good one; what is behind it handles errors and stays.
        var done = -1
        steps(code.at) { at, op -> if (op == 0x11 && done < 0) done = at + 2 }
        val from = code.at + 16
        if (done < from + 6) throw CloneError(NO_LITE)

        rename(spare, settings.ascii())
        put16(skip, 0)
        put16(skip + 2, 0)
        for (at in from until done step 2) put16(at, 0)
        put16(from, 0x001A)     // const-string v0, settings
        put16(from + 2, spare)
        put16(from + 4, 0x0011) // return-object v0
        return pack()
    }

    /**
     * Changes text [i]. The section with the texts moves to the end of the file, as it no longer
     * fits. From here on [b] is a copy, the only one, already in its final size.
     */
    private fun rename(i: Int, text: ByteArray) {
        if (text.size > 0x3FFF || i == 0 || i == texts - 1 || compare(i - 1, text) >= 0 || compare(i + 1, text) <= 0) {
            throw CloneError("the new text doesn't fit in the list of texts")
        }
        var start = Int.MAX_VALUE
        var last = 0
        for (k in 0 until texts) {
            val at = textPlace(k)
            start = minOf(start, at)
            last = maxOf(last, at)
        }
        uleb(last)
        val end = end(next) + 1
        val here = textPlace(i)
        val past = end(letters(i)) + 1
        val head = if (text.size > 127) 2 else 1 // the length in front
        val grown = here + head + text.size + 1 - past
        val to = (b.size + 3) / 4 * 4
        val moved = to - start

        val old = b
        b = old.copyOf((to + end - start + grown + 3) / 4 * 4)
        b.fill(0, start, end)
        old.copyInto(b, to, start, here)
        if (head == 1) {
            b[here + moved] = text.size.toByte()
        } else {
            b[here + moved] = (text.size and 0x7F or 0x80).toByte()
            b[here + moved + 1] = (text.size shr 7).toByte()
        }
        text.copyInto(b, here + moved + head)
        old.copyInto(b, past + moved + grown, past, end)
        for (k in 0 until texts) {
            val at = textPlace(k)
            put32(textOff + 4 * k, at + moved + if (at > here) grown else 0)
        }

        // The table of sections is sorted by place.
        val count = u32(mapOff)
        if (count > 0xFFFF) damaged()
        val rows = List(count) {
            val at = mapOff + 4 + 12 * it
            val kind = u16(at)
            MapRow(kind, u16(at + 2), u32(at + 4), u32(at + 8) + if (kind == MAP_STRING_DATA) moved else 0)
        }
        rows.sortedBy { it.at }.forEachIndexed { k, row ->
            val at = mapOff + 4 + 12 * k
            put16(at, row.kind)
            put16(at + 2, row.unused)
            put32(at + 4, row.size)
            put32(at + 8, row.at)
        }
    }

    /** Sets size and checksums. */
    private fun pack(): ByteArray {
        val data = b.size - u32(108)
        if (data < 0) damaged()
        put32(32, b.size)
        put32(104, data)
        MessageDigest.getInstance("SHA-1").apply { update(b, 32, b.size - 32) }.digest().copyInto(b, 12)
        put32(8, Adler32().apply { update(b, 12, b.size - 12) }.value.toInt())
        return b
    }
}
