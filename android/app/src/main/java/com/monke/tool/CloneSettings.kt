package com.monke.tool

import java.math.BigInteger
import java.util.Locale
import java.util.SortedMap
import java.util.TreeMap

/*
 * The settings of the Client Cloner: which clones there are and what each one
 * is like. It reads and writes the same clones.json as the AppCloner project,
 * with the same rules and error texts.
 */

private const val FILE = "clones.json"
private const val WINDOW_FLOATING = "floating"
private const val WINDOW_REGULAR = "regular"
private const val LAST_CLONE = 702 // ZZ, the last one the settings file can name

/** In the order in which an error text lists them. */
internal val CLONE_OPTIONS: Set<String> =
    linkedSetOf("folder", "floating", "regular", "label", "package", "keep_icon", "target_sdk", "headless")

internal val DEFAULT_CLONE_SET = CloneSet(
    linkedMapOf("floating" to false, "regular" to false, "folder" to "shared"),
    sortedMapOf(1 to emptyMap(), 2 to emptyMap(), 3 to emptyMap()),
)

/** 1 = A, 26 = Z, 27 = AA. */
internal fun cloneLetters(n: Int): String {
    val s = StringBuilder()
    var left = n
    while (left > 0) {
        s.append('A' + (left - 1) % 26)
        left = (left - 1) / 26
    }
    return s.reverse().toString()
}

internal fun cloneNumber(letters: String): Int {
    if (!isCloneName(letters)) throw CloneError(notACloneName(letters))
    return letters.fold(0) { n, c -> n * 26 + (c - 'A' + 1) }
}

private fun isCloneName(s: String) = s.length in 1..2 && s.all { it in 'A'..'Z' }

private fun notACloneName(s: String) = "a clone is named by its letter, A to ZZ, not ${quoted(s)}"

/** Everything about one clone, from its number and its merged options. */
internal fun jobOf(number: Int, o: CloneOptions): CloneJob {
    val x = cloneLetters(number)
    val floating = o["floating"] == true
    val regular = o["regular"] == true
    if (floating && regular) throw CloneError("clone $x can't be floating and regular")
    val ownLabel = o["label"] as String?
    val ownPkg = o["package"] as String?
    val label = (ownLabel ?: if (floating) "Astral [{}]*" else "Astral [{}]").replace("{}", x)
    val pkg = (ownPkg ?: if (floating) "astral.float{}" else "astral.{}").replace("{}", x)
    val targetSdk = o["target_sdk"] as Int?
    if (strip(label).isEmpty() || (targetSdk ?: 1) < 1) {
        throw CloneError("the label can't be empty and the target SDK must be at least 1")
    }
    if (!isPackage(pkg)) throw CloneError("not a valid package name: $pkg")
    // The name for the APK. A label without {} is the same for every clone.
    val name = when {
        ownLabel == null -> "Astral [$x]" + if (floating) " Floating" else ""
        "{}" in ownLabel -> label
        else -> pkg
    }
    val choice = strip(o["folder"] as String? ?: "shared")
    val own = lower(choice) == "own"
    val folder = when {
        lower(choice) == "shared" -> null
        // The letter says enough for our own names, another package may use the same letter.
        own -> folderName(if (ownPkg != null) pkg else x, floating)
        else -> folderName(choice)
    }
    return CloneJob(
        number = number,
        label = label,
        pkg = pkg,
        file = name.map { if (it < ' ' || it in "<>:\"/\\|?*") '_' else it }.joinToString(""),
        folder = folder,
        own = own,
        floating = floating,
        regular = regular,
        keepIcon = o["keep_icon"] == true,
        targetSdk = targetSdk,
        headless = o["headless"] == true,
    )
}

/** Refuses a set in which clones would replace each other or meet in a folder that is meant for one. */
internal fun separate(jobs: List<CloneJob>) {
    fun once(what: String, names: List<String>) {
        val count = names.groupingBy { it }.eachCount()
        names.firstOrNull { count.getValue(it) > 1 }?.let { throw CloneError("two clones have the $what $it") }
    }
    once("package name", jobs.map { lower(it.pkg) })
    once("file name", jobs.map { lower(it.file) })
    val used = jobs.groupingBy { lower(it.folder ?: "") }.eachCount()
    for (j in jobs) {
        if (j.own && used.getValue(lower(j.folder ?: "")) > 1) {
            throw CloneError("${j.label} should have its own folder, but another clone uses ${j.folder} too")
        }
    }
}

/** What holds for clone [number]: the defaults with its own options on top. */
internal fun optionsOf(set: CloneSet, number: Int): CloneOptions = merged(set.defaults, set.clones[number].orEmpty())

private fun merged(defaults: CloneOptions, own: CloneOptions): CloneOptions {
    val all = LinkedHashMap(defaults)
    all.putAll(own)
    // A clone's own choice of window replaces the default one.
    if (own["floating"] == true && "regular" !in own) all["regular"] = false
    if (own["regular"] == true && "floating" !in own) all["floating"] = false
    return all
}

/** All clones of [set], in the order of their numbers. Throws if one of them is wrong or two get in each other's way. */
internal fun jobsOf(set: CloneSet): List<CloneJob> {
    if (set.clones.isEmpty()) throw CloneError("there are no clones in the list")
    optionProblem("defaults", set.defaults)?.let { throw CloneError(it) }
    for ((n, o) in set.clones) optionProblem(cloneLetters(n), o)?.let { throw CloneError(it) }
    return set.clones.keys.map { jobOf(it, optionsOf(set, it)) }.also(::separate)
}

private fun optionProblem(who: String, options: Map<*, *>): String? {
    for ((k, v) in options) {
        val right = when (k) {
            !in CLONE_OPTIONS ->
                return "$who: unknown option ${quoted(k.toString())}; there are ${CLONE_OPTIONS.joinToString()}"
            "target_sdk" -> if (v is BigInteger) return "$who: target_sdk is out of range" else v is Int
            "folder", "label", "package" -> v is String
            else -> v is Boolean
        }
        if (!right) return "$who: $k has the wrong kind of value"
    }
    return null
}

/**
 * [count] clones from number [start] on, all with the options [o]. The package
 * is [prefix] and the letter; null leaves the usual names.
 */
internal fun quickSet(count: Int, start: Int, prefix: String?, o: CloneOptions): CloneSet {
    if (count < 1 || start < 1) throw CloneError("the number of clones and the first clone must be at least 1")
    val last = start.toLong() + count - 1
    if (last > LAST_CLONE) throw CloneError("clones go from A to ZZ (number $LAST_CLONE), this would go up to $last")
    val clones = TreeMap<Int, CloneOptions>()
    for (n in start..last.toInt()) clones[n] = emptyMap()
    val set = CloneSet(if (prefix == null) o else o + ("package" to "$prefix{}"), clones)
    jobsOf(set) // only for its checks
    return set
}

/** The options with another window: "regular", "resizable", "floating", or null for the same as all clones. */
internal fun withWindow(o: CloneOptions, window: String?): CloneOptions {
    val rest = o - setOf("floating", "regular")
    return when (window) {
        null -> rest
        WINDOW_FLOATING -> rest + ("floating" to true)
        WINDOW_REGULAR -> rest + ("regular" to true)
        // Both are said, or a default would still count.
        else -> rest + mapOf("floating" to false, "regular" to false)
    }
}

/** The window these options ask for, see [withWindow]. Null: they say nothing about it. */
internal fun windowOf(o: CloneOptions): String? = when {
    o["floating"] == true -> WINDOW_FLOATING
    o["regular"] == true -> WINDOW_REGULAR
    "floating" in o || "regular" in o -> "resizable"
    else -> null
}

/** Reads clones.json. Whatever is wrong with it, down to the clones themselves, is a [CloneError]. [empty]: a list without clones is fine, as Monke's own file may have it. */
internal fun readCloneSet(text: String, empty: Boolean = false): CloneSet {
    fun bad(why: String) = CloneError("$FILE: $why")
    val data = Json(text.removePrefix("\uFEFF").replace("\r\n", "\n").replace('\r', '\n')).read() as? Map<*, *>
    val list = data?.get("clones")
    if (data == null || data.keys.any { it != "defaults" && it != "clones" } || isNothing(list) && !(empty && list is Map<*, *>)) {
        throw CloneError("$FILE needs \"clones\" and may have \"defaults\", nothing else")
    }
    if (list !is Map<*, *>) throw bad("\"clones\" must be a list of letters with options, like \"A\": {}")

    val parts = LinkedHashMap<String, Any?>()
    parts["defaults"] = if ("defaults" in data) data["defaults"] else emptyMap<String, Any>()
    for ((who, o) in list) parts[who as String] = o
    val options = parts.mapValues { (who, o) ->
        if (o !is Map<*, *>) throw bad("$who needs options between { }")
        // Retire Lite without making existing saved clone sets unreadable.
        if ("lite" in o && o["lite"] !is Boolean) throw bad("$who: lite has the wrong kind of value")
        val current = o.filterKeys { it != "lite" }
        optionProblem(who, current)?.let { throw bad(it) }
        @Suppress("UNCHECKED_CAST") // just checked
        current as CloneOptions
    }
    val defaults = options.getValue("defaults")

    // In the order of the file, so that the first mistake in it is the one that is named.
    val clones: SortedMap<Int, CloneOptions> = TreeMap()
    val jobs = list.keys.map { key ->
        val who = key as String
        if (!isCloneName(who)) throw bad(notACloneName(who))
        val number = cloneNumber(who)
        val own = options.getValue(who)
        clones[number] = own
        jobOf(number, merged(defaults, own))
    }
    separate(jobs)
    return CloneSet(defaults, clones)
}

/** The text for clones.json. It does not check the clones: a set that [jobsOf] refuses can't be read again. */
internal fun writeCloneSet(set: CloneSet): String {
    fun line(o: CloneOptions) = o.entries.joinToString(", ", "{", "}") { (k, v) ->
        jsonText(k) + ": " + if (v is String) jsonText(v) else v.toString()
    }
    val clones = set.clones.entries.joinToString(",\n") { (n, o) -> "    ${jsonText(cloneLetters(n))}: ${line(o)}" }
    return "{\n  \"defaults\": ${line(set.defaults)},\n  \"clones\": {\n$clones\n  }\n}\n"
}

private fun jsonText(s: String): String = buildString {
    append('"')
    for ((i, c) in s.withIndex()) {
        val half = c.isHighSurrogate() && s.getOrNull(i + 1)?.isLowSurrogate() != true ||
            c.isLowSurrogate() && s.getOrNull(i - 1)?.isHighSurrogate() != true
        when {
            c == '"' || c == '\\' -> append('\\').append(c)
            c < ' ' || half -> append("\\u%04x".format(Locale.ROOT, c.code)) // half a character can't be saved as UTF-8
            else -> append(c)
        }
    }
    append('"')
}

private fun isPackage(s: String): Boolean {
    val parts = s.split('.')
    return parts.size > 1 && parts.all { p ->
        p.isNotEmpty() && isLatin(p[0]) && p.all { isLatin(it) || it in '0'..'9' || it == '_' }
    }
}

private fun isLatin(c: Char) = c in 'a'..'z' || c in 'A'..'Z'

private fun lower(s: String) = s.lowercase(Locale.ROOT)

/** Python's idea of white space; Kotlin's trim() has a slightly different one. */
private fun strip(s: String) = s.trim {
    it in '\t'..'\r' || it in '\u001c'..' ' || it == '\u0085' || it == '\u00a0' || it == '\u1680' ||
        it in '\u2000'..'\u200a' || it == '\u2028' || it == '\u2029' || it == '\u202f' || it == '\u205f' || it == '\u3000'
}

/** Text in quotes with everything invisible spelled out, as Python shows it. */
private fun quoted(s: String): String = buildString {
    val quote = if ('\'' in s && '"' !in s) '"' else '\''
    append(quote)
    var i = 0
    while (i < s.length) {
        val c = s.codePointAt(i)
        i += Character.charCount(c)
        when {
            c == quote.code || c == '\\'.code -> append('\\').appendCodePoint(c)
            c == '\n'.code -> append("\\n")
            c == '\r'.code -> append("\\r")
            c == '\t'.code -> append("\\t")
            c == ' '.code || !isInvisible(c) -> appendCodePoint(c)
            c <= 0xff -> append("\\x%02x".format(Locale.ROOT, c))
            c <= 0xffff -> append("\\u%04x".format(Locale.ROOT, c))
            else -> append("\\U%08x".format(Locale.ROOT, c))
        }
    }
    append(quote)
}

private fun isInvisible(c: Int) = when (Character.getType(c).toByte()) {
    Character.CONTROL, Character.FORMAT, Character.SURROGATE, Character.PRIVATE_USE, Character.UNASSIGNED,
    Character.LINE_SEPARATOR, Character.PARAGRAPH_SEPARATOR, Character.SPACE_SEPARATOR -> true
    else -> false
}

/** What counts as "no clones": missing, null, false, 0, or an empty text, list or object. */
private fun isNothing(v: Any?) = when (v) {
    null, false, 0, 0.0, -0.0, "" -> true
    is Collection<*> -> v.isEmpty()
    is Map<*, *> -> v.isEmpty()
    else -> false
}

/**
 * A strict JSON reader. Android's own one forgives too much and keeps only the
 * last of two equal names, so a clone listed twice would vanish without a word.
 * The error texts are those of Python's reader.
 */
private class Json(private val s: String) {
    private var at = 0

    fun read(): Any? {
        space()
        val v = value(0)
        space()
        if (at < s.length) fail("Extra data", at)
        return v
    }

    private fun fail(why: String, pos: Int): Nothing {
        // Whole characters, not Java's halves.
        val line = s.substring(0, pos).count { it == '\n' } + 1
        val column = s.codePointCount(s.lastIndexOf('\n', pos - 1) + 1, pos) + 1
        throw CloneError("$FILE can't be read: $why: line $line column $column (char ${s.codePointCount(0, pos)})")
    }

    private fun peek(): Char? = s.getOrNull(at)

    private fun space() {
        while (at < s.length && s[at] in " \t\n\r") at++
    }

    private fun value(depth: Int): Any? {
        if (depth > 50) fail("Too many levels", at)
        return when (peek()) {
            '"' -> string()
            '{' -> obj(depth)
            '[' -> array(depth)
            else -> word() ?: number()
        }.let { if (it === NULL) null else it }
    }

    private fun word(): Any? {
        val (name, v) = WORDS.firstOrNull { s.startsWith(it.first, at) } ?: return null
        at += name.length
        return v
    }

    private fun digits(from: Int): Int {
        var i = from
        while (i < s.length && s[i] in '0'..'9') i++
        return i
    }

    private fun number(): Any {
        val from = at
        val first = if (peek() == '-') at + 1 else at
        var end = if (s.getOrNull(first) == '0') first + 1 else digits(first)
        if (end == first) fail("Expecting value", from)
        val whole = end
        if (s.getOrNull(end) == '.') digits(end + 1).let { if (it > end + 1) end = it }
        if (s.getOrNull(end) == 'e' || s.getOrNull(end) == 'E') {
            val sign = s.getOrNull(end + 1)
            val start = if (sign == '-' || sign == '+') end + 2 else end + 1
            digits(start).let { if (it > start) end = it }
        }
        at = end
        val text = s.substring(from, end)
        if (end > whole) return text.toDouble()
        if (whole - first > 4300) fail("Number too long", from)
        return text.toIntOrNull() ?: BigInteger(text)
    }

    private fun array(depth: Int): List<Any?> {
        val out = ArrayList<Any?>()
        at++
        space()
        if (peek() != ']') {
            while (true) {
                out.add(value(depth + 1))
                if (!more(']', "array")) break
            }
        }
        at++
        return out
    }

    private fun obj(depth: Int): Map<String, Any?> {
        val out = LinkedHashMap<String, Any?>()
        var twice = false
        at++
        space()
        if (peek() != '}') {
            while (true) {
                if (peek() != '"') fail("Expecting property name enclosed in double quotes", at)
                val name = string()
                space()
                if (peek() != ':') fail("Expecting ':' delimiter", at)
                at++
                space()
                if (name in out) twice = true
                out[name] = value(depth + 1)
                if (!more('}', "object")) break
            }
        }
        at++
        if (twice) throw CloneError("$FILE: something is listed twice")
        return out
    }

    /** After a value: true if another one follows, false at the [close] sign. */
    private fun more(close: Char, what: String): Boolean {
        space()
        if (peek() == close) return false
        if (peek() != ',') fail("Expecting ',' delimiter", at)
        val comma = at++
        space()
        if (peek() == close) fail("Illegal trailing comma before end of $what", comma)
        return true
    }

    private fun string(): String {
        val from = at++
        val out = StringBuilder()
        while (true) {
            val c = peek() ?: fail("Unterminated string starting at", from)
            if (c < ' ') fail("Invalid control character at", at)
            at++
            if (c == '"') return out.toString()
            if (c != '\\') {
                out.append(c)
                continue
            }
            when (val e = peek() ?: fail("Unterminated string starting at", from)) {
                '"', '\\', '/' -> out.append(e)
                'b' -> out.append('\b')
                'f' -> out.append('\u000c')
                'n' -> out.append('\n')
                'r' -> out.append('\r')
                't' -> out.append('\t')
                'u' -> {
                    val hex = s.substring(at + 1, minOf(at + 5, s.length))
                    if (hex.length < 4 || !hex.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) {
                        fail("Invalid \\uXXXX escape", at)
                    }
                    out.append(hex.toInt(16).toChar())
                    at += 4
                }
                else -> fail("Invalid \\escape", at - 1)
            }
            at++
        }
    }

    private companion object {
        val NULL = Any()
        val WORDS = listOf(
            "null" to NULL, "true" to true, "false" to false,
            "NaN" to Double.NaN, "Infinity" to Double.POSITIVE_INFINITY, "-Infinity" to Double.NEGATIVE_INFINITY,
        )
    }
}
