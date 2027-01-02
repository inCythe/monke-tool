package com.monke.tool

import java.nio.Buffer
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** What the manifest of an APK says about it. */
internal data class ApkInfo(val pkg: String, val versionName: String, val versionCode: Int, val targetSdk: Int?)

private const val XML_POOL = 0x0001
private const val XML_IDS = 0x0180
private const val XML_START = 0x0102
private const val XML_END = 0x0103

private const val T_REF = 0x01
private const val T_STRING = 0x03
private const val T_INT = 0x10
private const val T_BOOL = 0x12

private const val A_THEME = 0x01010000
private const val A_LABEL = 0x01010001
private const val A_ICON = 0x01010002
private const val A_NAME = 0x01010003
private const val A_EXPORTED = 0x01010010
private const val A_PROCESS = 0x01010011
private const val A_AFFINITY = 0x01010012
private const val A_AUTH = 0x01010018
private const val A_VALUE = 0x01010024
private const val A_VERSION_CODE = 0x0101021B
private const val A_VERSION_NAME = 0x0101021C
private const val A_TARGET = 0x01010270
private const val A_RESIZE = 0x010104F6
private const val A_ROUND_ICON = 0x0101052C
private val A_PERMS = 0x01010006..0x01010008 // permission, read-, writePermission

private const val SEE_THROUGH = 0x01030010 // android:style/Theme.Translucent.NoTitleBar
private const val ANDROID_NS = "http://schemas.android.com/apk/res/android"

/** Lets several visible clones stay active on Android 9; newer versions should not need it. */
private const val MULTI_RESUME = "android.allow_multiple_resumed_activities"
private const val NONE = -1

/** Far more text than a real manifest has. Damaged offsets could otherwise read the same bytes again and again. */
private const val MAX_TEXT = 4_000_000

private fun damaged(): Nothing = throw CloneError("AndroidManifest.xml is damaged")

private fun ByteArray.u8(at: Int) = this[at].toInt() and 0xFF
private fun ByteArray.u16(at: Int) = u8(at) or (u8(at + 1) shl 8)
private fun ByteArray.i32(at: Int) = u16(at) or (u16(at + 2) shl 16)

/** The cast matters: ByteBuffer has a position(Int) of its own only since Android 9. */
private fun ByteArray.le(at: Int = 0): ByteBuffer =
    ByteBuffer.wrap(this).order(ByteOrder.LITTLE_ENDIAN).also { (it as Buffer).position(at) }

private class XmlChunk(val kind: Int, var bytes: ByteArray)

/** A string pool that only grows, so existing indices stay valid. */
private class ManifestPool(private val b: ByteArray) {
    private val items = ArrayList<String>()
    private val added = HashMap<String, Int>()
    private var total = 0

    init {
        if (b.size < 28) damaged()
        val head = b.u16(2)
        val count = b.i32(8)
        val utf8 = b.i32(16) and 0x100 != 0
        val start = b.i32(20)
        if (b.i32(12) != 0) throw CloneError("manifest string pool has styles, which is not supported")
        if (count < 0 || start < 0 || head + 4L * count > b.size) damaged()
        for (i in 0 until count) {
            val offset = b.i32(head + 4 * i)
            if (offset < 0 || start.toLong() + offset > b.size) damaged()
            keep(if (utf8) readUtf8(start + offset) else readUtf16(start + offset))
        }
    }

    operator fun get(i: Int): String = items.getOrNull(i) ?: damaged()

    fun indexOf(s: String) = items.indexOf(s)

    fun add(s: String): Int = added.getOrPut(s) {
        keep(s)
        items.size - 1
    }

    private fun keep(s: String) {
        total += s.length
        if (total > MAX_TEXT) damaged()
        items.add(s)
    }

    private fun need(at: Int, bytes: Long) {
        if (at + bytes > b.size) damaged()
    }

    private fun readUtf16(at: Int): String {
        var p = at
        need(p, 2)
        var n = b.u16(p).toLong()
        p += 2
        if (n and 0x8000 != 0L) {
            need(p, 2)
            n = (n and 0x7FFF shl 16) or b.u16(p).toLong()
            p += 2
        }
        need(p, 2 * n)
        return String(CharArray(n.toInt()) { b.u16(p + 2 * it).toChar() })
    }

    /** Character count, byte count, bytes. */
    private fun readUtf8(at: Int): String {
        var p = at
        need(p, 1)
        p += if (b.u8(p) and 0x80 != 0) 2 else 1
        need(p, 1)
        var n = b.u8(p++)
        if (n and 0x80 != 0) {
            need(p, 1)
            n = (n and 0x7F shl 8) or b.u8(p++)
        }
        need(p, n.toLong())
        return decode(p, p + n)
    }

    /** Java's own decoder refuses the halves of an emoji, which the SDK tools write one by one. */
    private fun decode(from: Int, to: Int): String {
        val s = StringBuilder(to - from)
        var p = from
        while (p < to) {
            val c = b.u8(p++)
            val more = when (c) {
                in 0x00..0x7F -> 0
                in 0xC2..0xDF -> 1
                in 0xE0..0xEF -> 2
                in 0xF0..0xF4 -> 3
                else -> damaged()
            }
            if (to - p < more) damaged()
            var v = if (more == 0) c else c and (0x3F shr more)
            repeat(more) {
                val next = b.u8(p++)
                if (next and 0xC0 != 0x80) damaged()
                v = (v shl 6) or (next and 0x3F)
            }
            if (more == 2 && v < 0x800 || more == 3 && v !in 0x10000..0x10FFFF) damaged()
            s.appendCodePoint(v)
        }
        return s.toString()
    }

    /** Always written as UTF-16; the sorted and UTF-8 flags are cleared. */
    fun pack(): ByteArray {
        val start = 28 + 4 * items.size
        val text = items.sumOf { (if (it.length < 0x8000) 4 else 6) + 2 * it.length }
        val size = start + (text + 3) / 4 * 4
        val out = ByteArray(size)
        val offsets = out.le()
        offsets.putShort(XML_POOL.toShort()).putShort(28).putInt(size).putInt(items.size)
            .putInt(0).putInt(0).putInt(start).putInt(0)
        val data = out.le(start)
        for (s in items) {
            offsets.putInt(data.position() - start)
            if (s.length >= 0x8000) data.putShort((s.length shr 16 or 0x8000).toShort())
            data.putShort(s.length.toShort())
            for (c in s) data.putChar(c)
            data.putShort(0)
        }
        return out
    }
}

/** One attribute of an element: its place in the chunk, resource id (0 = none) and name. */
private class XmlAttr(val chunk: XmlChunk, val at: Int, val index: Int, val id: Int, val name: String) {
    val kind get() = chunk.bytes.u8(at + 15)
    val value get() = chunk.bytes.i32(at + 16)
}

/** A binary AndroidManifest.xml as its chunks. */
private class ManifestXml(data: ByteArray) {
    var chunks = ArrayList<XmlChunk>()
    val pool: ManifestPool
    private val ids: IntArray

    init {
        if (data.size < 8 || data.u16(0) != 0x0003 || data.i32(4) !in 0..data.size)
            throw CloneError("AndroidManifest.xml is not binary XML")
        val size = data.i32(4)
        var p = data.u16(2)
        while (p < size) {
            if (size - p < 8) damaged()
            val n = data.i32(p + 4)
            if (n < 8 || n > size - p) damaged()
            chunks.add(XmlChunk(data.u16(p), data.copyOfRange(p, p + n)))
            p += n
        }
        pool = ManifestPool((chunks.singleOrNull { it.kind == XML_POOL } ?: damaged()).bytes)
        val map = chunks.firstOrNull { it.kind == XML_IDS }?.bytes ?: ByteArray(8)
        ids = IntArray((map.size - 8) / 4) { map.i32(8 + 4 * it) }
        for (c in chunks) if (c.kind == XML_START) checkStart(c.bytes)
    }

    /** Everything after this may read the element and its attributes without looking at sizes. */
    private fun checkStart(b: ByteArray) {
        if (b.size < 36) damaged()
        val first = 16 + b.u16(24)
        val step = b.u16(26)
        val count = b.u16(28)
        if (first > b.size) damaged()
        if (count > 0 && (step < 20 || first + (count - 1L) * step + 20 > b.size)) damaged()
    }

    fun has(id: Int) = id in ids

    fun tag(c: XmlChunk) = pool[c.bytes.i32(20)]

    fun attrs(c: XmlChunk): List<XmlAttr> {
        val first = 16 + c.bytes.u16(24)
        val step = c.bytes.u16(26)
        return List(c.bytes.u16(28)) {
            val at = first + it * step
            val name = c.bytes.i32(at + 4)
            XmlAttr(c, at, name, ids.getOrElse(name) { 0 }, pool[name])
        }
    }

    inline fun each(use: (tag: String, a: XmlAttr) -> Unit) {
        for (c in chunks) if (c.kind == XML_START) {
            val tag = tag(c)
            for (a in attrs(c)) use(tag, a)
        }
    }

    fun text(a: XmlAttr): String? = if (a.kind == T_STRING) pool[a.value] else null

    fun put(a: XmlAttr, kind: Int, value: Int) {
        a.chunk.bytes.le(a.at + 8).putInt(if (kind == T_STRING) value else NONE)
            .putShort(8).put(0).put(kind.toByte()).putInt(value)
    }

    fun put(a: XmlAttr, value: String) = put(a, T_STRING, pool.add(value))

    fun packageName(): String {
        var found: String? = null
        each { tag, a -> if (found == null && isPackage(tag, a)) found = text(a).orEmpty() }
        return found?.ifEmpty { null } ?: throw CloneError("the manifest has no package name")
    }

    fun isPackage(tag: String, a: XmlAttr) = tag == "manifest" && a.id == 0 && a.name == "package"

    /** [value] is an Int, or a String that goes into the pool. */
    fun attribute(id: Int, kind: Int, value: Any): ByteArray {
        val v = if (value is String) pool.add(value) else value as Int
        return ByteArray(20).also {
            it.le().putInt(pool.indexOf(ANDROID_NS)).putInt(ids.indexOf(id)).putInt(if (kind == T_STRING) v else NONE)
                .putShort(8).put(0).put(kind.toByte()).putInt(v)
        }
    }

    /** An empty element as [start, end] chunks. Android wants attributes in order of their id. */
    fun element(tag: String, vararg attrs: Triple<Int, Int, Any>): List<XmlChunk> {
        val name = pool.add(tag)
        val body = attrs.sortedBy { it.first }.map { (id, kind, value) -> attribute(id, kind, value) }
        val start = ByteArray(36 + 20 * body.size)
        start.le().putShort(XML_START.toShort()).putShort(16).putInt(start.size).putInt(0).putInt(NONE)
            .putInt(NONE).putInt(name).putShort(20).putShort(20).putShort(body.size.toShort())
        body.forEachIndexed { i, a -> a.copyInto(start, 36 + 20 * i) }
        val end = ByteArray(24)
        end.le().putShort(XML_END.toShort()).putShort(16).putInt(24).putInt(0).putInt(NONE).putInt(NONE).putInt(name)
        return listOf(XmlChunk(XML_START, start), XmlChunk(XML_END, end))
    }

    /** Puts <meta-data name=[flag] value=true> first in <application>, replacing any other. */
    fun setAppFlag(flag: String) {
        if (pool.indexOf(ANDROID_NS) < 0 || !has(A_NAME) || !has(A_VALUE))
            throw CloneError("the manifest has no meta-data to copy the form of")
        for (i in chunks.indices.reversed()) {
            val c = chunks[i]
            if (c.kind != XML_START || tag(c) != "meta-data" || attrs(c).none { text(it) == flag }) continue
            if (chunks.getOrNull(i + 1)?.kind != XML_END) throw CloneError("unexpected content in $flag")
            chunks.subList(i, i + 2).clear()
        }
        val app = chunks.indices.filter { chunks[it].kind == XML_START && tag(chunks[it]) == "application" }
        if (app.size != 1) throw CloneError("expected one application, found ${app.size}")
        chunks.addAll(app[0] + 1, element("meta-data", Triple(A_NAME, T_STRING, flag), Triple(A_VALUE, T_BOOL, NONE)))
    }

    /** Lets the client's own screens float; the added classes.dex has the code that runs in the clone. */
    fun makeFloating(old: String, new: String) {
        if (!has(A_THEME) || !has(A_EXPORTED) || !has(A_AUTH))
            throw CloneError("the manifest lacks what a floating window needs")
        var done = 0
        var appTheme: Int? = null
        val out = ArrayList<XmlChunk>(chunks.size + 64)
        for (c in chunks) {
            if (c.kind != XML_START) {
                out.add(c)
                continue
            }
            val tag = tag(c)
            val attrs = attrs(c).associateBy { ids.getOrElse(it.index) { index -> index } }
            val own = attrs[A_THEME]
            if (tag == "application") {
                appTheme = own?.value ?: throw CloneError("the application has no theme")
                // Clones snap to each other. Since Android 11 an app only sees another one that it
                // asks for by an intent, and only an exported part answers to that.
                val action = element("action", Triple(A_NAME, T_STRING, "astral.floating.WHERE"))
                val queries = element("queries")
                val intent = element("intent")
                // The + menu lists all apps with an icon on the home screen.
                val home = element("action", Triple(A_NAME, T_STRING, "android.intent.action.MAIN")) +
                    element("category", Triple(A_NAME, T_STRING, "android.intent.category.LAUNCHER"))
                // A clone whose bar is touched comes to the front. Granted without asking.
                out += element("uses-permission", Triple(A_NAME, T_STRING, "android.permission.REORDER_TASKS"))
                out += queries[0]
                out += listOf(intent[0]) + action + intent[1]
                out += listOf(intent[0]) + home + intent[1]
                out += queries[1]
                out += c
                val provider = element(
                    "provider",
                    Triple(A_NAME, T_STRING, "astral.floating.FloatingWindow"),
                    Triple(A_EXPORTED, T_BOOL, NONE),
                    Triple(A_AUTH, T_STRING, "$new.astral.floating"),
                )
                val wanted = element("intent-filter")
                out += listOf(provider[0], wanted[0]) + action + listOf(wanted[1], provider[1])
                continue
            }
            out.add(c)
            if (tag != "activity" || A_PROCESS in attrs) continue
            if (!pool[(attrs[A_NAME] ?: damaged()).value].startsWith("$old.")) continue
            val theme = own?.value ?: appTheme ?: damaged()
            if (theme ushr 24 != 0x7F) continue // one of Android's own themes: invisible or see-through already
            if (own != null) c.bytes.le(own.at + 15).put(T_REF.toByte()).putInt(SEE_THROUGH)
            else addFirst(c, attribute(A_THEME, T_REF, SEE_THROUGH))
            out += element("meta-data", Triple(A_NAME, T_STRING, "astral.floating.theme"), Triple(A_VALUE, T_INT, theme))
            done++
        }
        if (done == 0) throw CloneError("found no screens to make floating")
        chunks = out
    }

    fun addHeadless(pkg: String) = addControl(pkg, "astral.render.RenderControl", "render")
    fun addLogin(pkg: String) = addControl(pkg, "astral.login.CookieControl", "login")
    fun hasLogin(pkg: String): Boolean = pool.indexOf("$pkg.monke.login") >= 0
    private fun addControl(pkg: String, name: String, suffix: String) {
        if (!has(A_NAME) || !has(A_EXPORTED) || !has(A_AUTH)) throw CloneError("Manifest cannot host the headless provider")
        if (pool.indexOf("$pkg.monke.$suffix") >= 0) throw CloneError("Client control provider already exists")
        val app = chunks.indexOfFirst { it.kind == XML_START && tag(it) == "application" }
        if (app < 0) throw CloneError("No application in manifest")
        chunks.addAll(app + 1, element("provider", Triple(A_NAME, T_STRING, name),
            Triple(A_EXPORTED, T_BOOL, NONE), Triple(A_AUTH, T_STRING, "$pkg.monke.$suffix")))
        val visible = element("package", Triple(A_NAME, T_STRING, "com.monke.tool"))
        val queries = chunks.indexOfFirst { it.kind == XML_START && tag(it) == "queries" }
        if (queries >= 0) chunks.addAll(queries + 1, visible)
        else {
            val pair = element("queries")
            chunks.addAll(app, listOf(pair[0]) + visible + pair[1])
        }
    }

    private fun addFirst(c: XmlChunk, attr: ByteArray) {
        val b = c.bytes
        val count = b.u16(28)
        // The three numbers after the count say where id, class and style are; the new attribute would move them.
        if (b.u16(26) != 20 || b.u16(30) or b.u16(32) or b.u16(34) != 0 || count == 0xFFFF)
            throw CloneError("an activity has an unknown layout")
        val first = 16 + b.u16(24)
        val more = b.copyOf(b.size + 20)
        attr.copyInto(more, first)
        b.copyInto(more, first + 20, first)
        more.le(4).putInt(more.size)
        more.le(28).putShort((count + 1).toShort())
        c.bytes = more
    }

    fun pack(): ByteArray {
        val parts = chunks.map { if (it.kind == XML_POOL) pool.pack() else it.bytes }
        val out = ByteArray(8 + parts.sumOf { it.size }).le()
        out.putShort(0x0003).putShort(8).putInt(out.capacity())
        for (part in parts) out.put(part)
        return out.array()
    }
}

internal fun readApkInfo(manifest: ByteArray): ApkInfo {
    val xml = ManifestXml(manifest)
    var name = ""
    var code = 0
    var target: Int? = null
    xml.each { tag, a ->
        val number = a.kind == T_INT || a.kind == T_INT + 1 // decimal or hexadecimal
        when {
            tag == "manifest" && a.id == A_VERSION_NAME -> name = xml.text(a).orEmpty()
            tag == "manifest" && a.id == A_VERSION_CODE && number -> code = a.value
            tag == "uses-sdk" && a.id == A_TARGET && number -> target = a.value
        }
    }
    return ApkInfo(xml.packageName(), name, code, target)
}

/** The manifest under the package name [new]. Class names are left alone. */
internal fun patchManifest(
    data: ByteArray,
    new: String,
    label: String?,
    resizeable: Boolean,
    targetSdk: Int?,
    floating: Boolean,
    oneIcon: Boolean,
    replacementIcon: Int? = null,
    headless: Boolean = false,
): ByteArray {
    val xml = ManifestXml(data)
    val old = xml.packageName()
    fun renamed(s: String) = if (s == old || s.startsWith("$old.")) new + s.substring(old.length) else s

    // Permissions the app itself declares: those have to be unique per package.
    val own = HashSet<String>()
    xml.each { tag, a ->
        if (tag == "permission" && a.id == A_NAME)
            own.add(xml.text(a) ?: throw CloneError("a permission in the manifest has no plain name"))
    }
    var labelled = false
    var icon = 0
    xml.each { tag, a ->
        val s = xml.text(a)
        when {
            xml.isPackage(tag, a) -> xml.put(a, new)
            a.id == A_AUTH && tag == "provider" -> {
                val names = s.orEmpty().split(";").map(::renamed)
                if (names.any { !it.startsWith(new) }) {
                    val shown = if (s.isNullOrEmpty()) "in the resources" else s
                    throw CloneError("provider name $shown can't be made unique; two clones would not install side by side")
                }
                xml.put(a, names.joinToString(";"))
            }
            s in own && (a.id in A_PERMS || a.id == A_NAME && "permission" in tag) -> xml.put(a, renamed(s!!))
            a.id == A_AFFINITY && !s.isNullOrEmpty() -> xml.put(a, renamed(s))
            a.id == A_LABEL && tag in setOf("application", "activity", "activity-alias") && !label.isNullOrEmpty() -> {
                xml.put(a, label)
                labelled = true
            }
            (a.id == A_ICON || a.id == A_ROUND_ICON) && tag in setOf("application", "activity", "activity-alias") && replacementIcon != null -> xml.put(a, T_REF, replacementIcon)
            a.id == A_ICON && tag == "application" -> icon = a.value
            // Roblox's other launcher icons
            (a.id == A_ICON || a.id == A_ROUND_ICON) && (tag == "activity" || tag == "activity-alias") && oneIcon && icon != 0 ->
                xml.put(a, T_REF, icon)
            a.id == A_RESIZE && resizeable -> xml.put(a, T_BOOL, NONE)
            a.id == A_TARGET && tag == "uses-sdk" && targetSdk != null && targetSdk != 0 -> xml.put(a, T_INT, targetSdk)
        }
    }
    if (!label.isNullOrEmpty() && !labelled) throw CloneError("the application has no label to replace")
    xml.setAppFlag(MULTI_RESUME)
    if (floating) xml.makeFloating(old, new)
    if (headless) xml.addHeadless(new)
    xml.addLogin(new)
    return xml.pack()
}

internal fun addCookieManifest(data: ByteArray, pkg: String): ByteArray {
    val xml = ManifestXml(data)
    if (xml.hasLogin(pkg)) return data
    xml.addLogin(pkg)
    return xml.pack()
}

internal fun hasCookieManifest(data: ByteArray, pkg: String): Boolean = ManifestXml(data).hasLogin(pkg)

/** Renames the package in resources.arsc, or getIdentifier() finds nothing. */
internal fun patchResources(data: ByteArray, old: String, new: String): ByteArray {
    if (new.length > 127) throw CloneError("package name is too long")
    fun broken(): Nothing = throw CloneError("resources.arsc is damaged")
    if (data.size < 12) broken()
    val found = ArrayList<Int>()
    var p = data.u16(2)
    while (p < data.size) {
        if (data.size - p < 8) broken()
        val n = data.i32(p + 4)
        if (n < 8 || n > data.size - p) broken()
        if (data.u16(p) == 0x0200) {
            if (n < 268) broken()
            val name = CharArray(128) { data.u16(p + 12 + 2 * it).toChar() }
            if (String(name).substringBefore('\u0000') == old) found.add(p + 12)
        }
        p += n
    }
    if (found.size != 1) throw CloneError("expected one resource package named $old, found ${found.size}")
    val name = new.toByteArray(Charsets.UTF_16LE).copyOf(256)
    return data.copyOf().also { name.copyInto(it, found[0]) }
}
