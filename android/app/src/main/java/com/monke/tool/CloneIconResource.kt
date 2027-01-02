package com.monke.tool

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Adds a private drawable without depending on PNG/WebP/adaptive icon names.
 * Existing strings, styled spans and resource IDs remain at their old indices. */
internal fun addCloneIconResource(data: ByteArray, pkg: String, path: String): Pair<ByteArray, Int> {
    fun u16(b: ByteArray, p: Int) = (b[p].toInt() and 255) or ((b[p + 1].toInt() and 255) shl 8)
    fun i32(b: ByteArray, p: Int) = ByteBuffer.wrap(b, p, 4).order(ByteOrder.LITTLE_ENDIAN).int
    fun buf(b: ByteArray) = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN)
    fun fail(): Nothing = throw CloneError("Unsupported resource table for clone icon")
    if (data.size < 12 || u16(data, 0) != 2 || u16(data, 2) != 12 || i32(data, 4) != data.size) fail()
    val chunks = ArrayList<ByteArray>()
    val ids = HashSet<Int>()
    var at = u16(data, 2)
    while (at < data.size) {
        if (at + 8 > data.size) fail()
        val n = i32(data, at + 4)
        if (n < 8 || n > data.size - at) fail()
        val c = data.copyOfRange(at, at + n)
        if (u16(c, 0) == 0x0200) ids += i32(c, 8)
        chunks += c; at += n
    }
    val poolAt = chunks.indexOfFirst { u16(it, 0) == 1 }
    if (poolAt < 0) fail()
    val pool = chunks[poolAt]
    if (pool.size < 28) fail()
    val head = u16(pool, 2)
    val count = i32(pool, 8)
    val styles = i32(pool, 12)
    val start = i32(pool, 20)
    val styleStart = i32(pool, 24)
    val oldEnd = if (styleStart == 0) pool.size else styleStart
    if (head < 28 || count < 0 || styles < 0 || head + 4L * (count + styles) > start || start > oldEnd || oldEnd > pool.size) fail()
    val utf8 = i32(pool, 16) and 0x100 != 0
    val encoded = if (utf8) {
        val bytes = path.toByteArray(Charsets.UTF_8)
        if (bytes.size >= 128 || path.length >= 128) fail()
        byteArrayOf(path.length.toByte(), bytes.size.toByte()) + bytes + byteArrayOf(0)
    } else {
        if (path.length >= 0x8000) fail()
        ByteArray(2).also { buf(it).putShort(path.length.toShort()) } + path.toByteArray(Charsets.UTF_16LE) + byteArrayOf(0, 0)
    }
    val extra = encoded.copyOf((encoded.size + 3) / 4 * 4)
    val enlarged = ByteArray(pool.size + 4 + extra.size)
    val offsetsEnd = head + count * 4
    pool.copyInto(enlarged, 0, 0, offsetsEnd)
    buf(enlarged).putInt(offsetsEnd, oldEnd - start)
    pool.copyInto(enlarged, offsetsEnd + 4, offsetsEnd, oldEnd)
    extra.copyInto(enlarged, oldEnd + 4)
    pool.copyInto(enlarged, oldEnd + 4 + extra.size, oldEnd)
    buf(enlarged).apply {
        putInt(4, enlarged.size); putInt(8, count + 1)
        putInt(16, i32(pool, 16) and 1.inv()) // a newly appended path is not sorted
        putInt(20, start + 4)
        putInt(24, if (styleStart == 0) 0 else styleStart + 4 + extra.size)
    }
    chunks[poolAt] = enlarged
    fun smallPool(s: String): ByteArray {
        val text = s.toByteArray(Charsets.UTF_8)
        val out = ByteArray(32 + (text.size + 3 + 3) / 4 * 4)
        buf(out).apply {
            putShort(1).putShort(28).putInt(out.size).putInt(1).putInt(0).putInt(0x100).putInt(32).putInt(0).putInt(0)
            put(s.length.toByte()).put(text.size.toByte()).put(text).put(0)
        }
        return out
    }
    val id = (0x92..0xfe).firstOrNull { it !in ids } ?: fail()
    val types = smallPool("drawable")
    val keys = smallPool("monke_clone_icon")
    val spec = ByteArray(20)
    buf(spec).apply { putShort(0x0202).putShort(16).putInt(20).put(1).put(0).putShort(0).putInt(1).putInt(0x40000000) }
    val type = ByteArray(104)
    buf(type).apply {
        putShort(0x0201).putShort(84).putInt(104).put(1).put(0).putShort(0).putInt(1).putInt(88)
        putInt(20, 64) // default ResTable_config
        putInt(84, 0) // entry offset
        putShort(88, 8).putShort(90, 2).putInt(92, 0)
        putShort(96, 8).put(98, 0).put(99, 3).putInt(100, count)
    }
    val resource = ByteArray(288 + types.size + keys.size + spec.size + type.size)
    buf(resource).apply {
        putShort(0x0200).putShort(288).putInt(resource.size).putInt(id)
        val name = (pkg.take(100) + ".monke_icons").toByteArray(Charsets.UTF_16LE)
        name.copyInto(resource, 12)
        putInt(268, 288).putInt(272, 1).putInt(276, 288 + types.size).putInt(280, 1).putInt(284, 0)
    }
    var p = 288
    for (c in listOf(types, keys, spec, type)) { c.copyInto(resource, p); p += c.size }
    chunks += resource
    val result = ByteArray(12 + chunks.sumOf { it.size })
    data.copyInto(result, 0, 0, 12)
    buf(result).putInt(4, result.size).putInt(8, i32(data, 8) + 1)
    p = 12
    for (c in chunks) { c.copyInto(result, p); p += c.size }
    return result to ((id shl 24) or (1 shl 16))
}
