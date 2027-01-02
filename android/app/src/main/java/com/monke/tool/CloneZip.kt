package com.monke.tool

import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.OutputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CharacterCodingException
import java.util.concurrent.CancellationException
import java.util.zip.CRC32
import java.util.zip.DataFormatException
import java.util.zip.Deflater
import java.util.zip.Inflater

// Android's ZipFile can't hand out compressed data, and compressing 150 MB again would take
// minutes. So the zip is read and written here, the way clone.py does it with Python's zipfile.

private const val LOCAL = 0x04034b50
private const val CENTRAL = 0x02014b50
private const val END = 0x06054b50
private const val STORED = 0
private const val DEFLATED = 8
private const val UTF8_NAME = 0x800
private const val DOS_TIME = 1 shl 11 or (1 shl 5) or 1 // 1981-01-01 01:01:02, as clone.py writes it
private const val DOS_DATE = 1 shl 9 or (1 shl 5) or 1
private const val CHANGED_MODE = 0x1800000 // rw-------, what Python gives the files it writes itself
private const val MAX_DIRECTORY = 32L shl 20
private const val MAX_READ = 64L shl 20

private fun u16(b: ByteBuffer, at: Int) = b.getShort(at).toInt() and 0xFFFF
private fun u32(b: ByteBuffer, at: Int) = b.getInt(at).toLong() and 0xFFFFFFFFL
private fun little(b: ByteArray) = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN)

/** One file of a zip as its central directory describes it. Offsets and sizes are checked when it is read. */
internal class ZipItem(
    val name: String, val method: Int, val crc: Int, val packed: Long, val size: Long, val header: Long,
)

/** A zip opened for reading: only its directory is kept in memory. */
internal class ApkZip(file: File) : Closeable {
    private val raf = try {
        RandomAccessFile(file, "r")
    } catch (e: IOException) {
        throw CloneError("can't open ${file.name}")
    }
    private var directory = 0L
    val items: List<ZipItem>
    private val byName = HashMap<String, ZipItem>()

    init {
        try {
            items = readDirectory()
            for (i in items) if (byName.put(i.name, i) != null) throw CloneError("the APK contains ${i.name} twice")
        } catch (e: Throwable) {
            raf.close()
            throw e
        }
    }

    val names: List<String> = items.map { it.name }

    private fun bytes(at: Long, n: Int): ByteArray {
        if (at < 0 || at + n > raf.length()) throw CloneError("the APK is damaged or cut off")
        return ByteArray(n).also { raf.seek(at); raf.readFully(it) }
    }

    private fun readDirectory(): List<ZipItem> {
        val length = raf.length()
        if (length > Int.MAX_VALUE) throw CloneError("the APK is too big")
        if (length < 22) throw CloneError("this is not an APK")
        val tail = little(bytes(maxOf(0, length - 22 - 0xFFFF), minOf(length, 22L + 0xFFFF).toInt()))
        val end = (tail.limit() - 22 downTo 0).firstOrNull {
            tail.getInt(it) == END && it + 22 + u16(tail, it + 20) == tail.limit()
        } ?: throw CloneError("this is not an APK, or its end is missing")
        val count = u16(tail, end + 10)
        val size = u32(tail, end + 12)
        directory = u32(tail, end + 16)
        if (count == 0xFFFF || size == 0xFFFFFFFFL || directory == 0xFFFFFFFFL) throw CloneError("zip64 APKs are not supported")
        if (u16(tail, end + 4) != 0 || u16(tail, end + 6) != 0 || u16(tail, end + 8) != count ||
            directory + size != length - tail.limit() + end || size > MAX_DIRECTORY
        ) throw CloneError("the APK's list of files is damaged")

        val b = little(bytes(directory, size.toInt()))
        val list = ArrayList<ZipItem>(count)
        var p = 0
        var sum = 0L
        while (p < b.limit()) {
            if (p + 46 > b.limit() || b.getInt(p) != CENTRAL) throw CloneError("the APK's list of files is damaged")
            val nameEnd = p + 46 + u16(b, p + 28)
            val next = nameEnd + u16(b, p + 30) + u16(b, p + 32)
            if (next > b.limit()) throw CloneError("the APK's list of files is damaged")
            val name = nameOf(b.array().copyOfRange(p + 46, nameEnd))
            if (u16(b, p + 8) and 1 != 0) throw CloneError("the APK is encrypted: $name")
            val i = ZipItem(name, u16(b, p + 10), b.getInt(p + 16), u32(b, p + 20), u32(b, p + 24), u32(b, p + 42))
            if (i.packed == 0xFFFFFFFFL || i.size == 0xFFFFFFFFL || i.header == 0xFFFFFFFFL) {
                throw CloneError("zip64 APKs are not supported")
            }
            sum += 30 + i.packed
            // Also keeps files that share their data from blowing up the copy.
            if (sum > directory) throw CloneError("the APK's list of files is damaged")
            list.add(i)
            p = next
        }
        if (list.size != count) throw CloneError("the APK's list of files is damaged")
        return list
    }

    /** Android reads names as UTF-8 whether or not the zip says so. */
    private fun nameOf(b: ByteArray): String = try {
        Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(b)).toString()
    } catch (e: CharacterCodingException) {
        throw CloneError("the APK contains an unreadable file name")
    }

    /** Where the data of [i] starts. */
    fun dataAt(i: ZipItem): Long {
        if (i.header + 30 > directory) throw CloneError("damaged zip entry: ${i.name}")
        val h = little(bytes(i.header, 30))
        val name = i.name.toByteArray()
        val start = i.header + 30 + u16(h, 26) + u16(h, 28)
        if (h.getInt(0) != LOCAL || u16(h, 26) != name.size || start + i.packed > directory ||
            !bytes(i.header + 30, name.size).contentEquals(name)
        ) throw CloneError("damaged zip entry: ${i.name}")
        return start
    }

    /** Passes the data of [i] on in pieces, still compressed. */
    fun raw(i: ZipItem, take: (ByteArray, Int) -> Unit) {
        var at = dataAt(i)
        var left = i.packed
        val buf = ByteArray(minOf(left, 1L shl 18).toInt())
        while (left > 0) {
            val n = minOf(left, buf.size.toLong()).toInt()
            raf.seek(at)
            raf.readFully(buf, 0, n)
            take(buf, n)
            at += n
            left -= n
        }
    }

    fun read(name: String): ByteArray {
        val i = byName[name] ?: throw CloneError("$name is not in this APK")
        if (i.size > MAX_READ) throw CloneError("$name is too big")
        // Deflate shrinks at most 1032 times, so a bigger promise is a lie.
        if (i.method == STORED && i.size != i.packed || i.size > i.packed * 1032) throw CloneError("damaged zip entry: $name")
        val out = ByteArray(i.size.toInt())
        var done = 0
        when (i.method) {
            STORED -> raw(i) { b, n -> b.copyInto(out, done, 0, n); done += n }
            DEFLATED -> {
                val z = Inflater(true)
                try {
                    val more = ByteArray(1)
                    raw(i) { b, n ->
                        z.setInput(b, 0, n)
                        while (!z.finished() && !z.needsInput()) {
                            // A full result still needs a call for the end mark; a byte more is damage.
                            val got = if (done < out.size) z.inflate(out, done, out.size - done) else z.inflate(more)
                            if (got > 0 && done == out.size || got == 0 && !z.finished() && !z.needsInput()) throw CloneError("damaged zip entry: $name")
                            done += got
                        }
                    }
                    if (!z.finished()) throw CloneError("damaged zip entry: $name")
                } catch (e: DataFormatException) {
                    throw CloneError("damaged zip entry: $name")
                } finally {
                    z.end()
                }
            }
            else -> throw CloneError("$name is compressed in an unknown way")
        }
        if (done != out.size || CRC32().apply { update(out) }.value.toInt() != i.crc) throw CloneError("damaged zip entry: $name")
        return out
    }

    /** The first file that is not where Android wants it (`zipalign -c -p 4`), or null. */
    fun misaligned(): String? = items.firstOrNull { it.method == STORED && dataAt(it) % alignment(it.name) != 0L }?.name

    override fun close() = raf.close()
}

private val SIGNATURE = Regex("META-INF/(MANIFEST\\.MF|[^/]+\\.(SF|RSA|DSA|EC))", RegexOption.IGNORE_CASE)

internal fun isSignature(name: String) = SIGNATURE.matches(name)

/** What zipalign wants for a file that is not compressed; it leaves folders alone. */
private fun alignment(name: String) = when {
    name.endsWith("/") -> 1
    name.endsWith(".so") -> 4096
    else -> 4
}

/** Compressed like Python's zipfile does at level 9. */
private fun deflate(data: ByteArray, step: () -> Unit): ByteArray {
    val z = Deflater(9, true)
    try {
        z.setInput(data)
        z.finish()
        val out = ByteArrayOutputStream(data.size / 2 + 64)
        val buf = ByteArray(1 shl 16)
        while (!z.finished()) {
            step()
            out.write(buf, 0, z.deflate(buf))
        }
        return out.toByteArray()
    } finally {
        z.end()
    }
}

/** Writes local headers and data straight away and the directory at the end. */
private class ZipWriter(private val out: OutputStream) {
    private val directory = ByteArrayOutputStream()
    private var at = 0L
    private var count = 0

    /** [i]'s header offset is ignored; the data must follow through [data]. */
    fun start(i: ZipItem, mode: Int) {
        val name = i.name.toByteArray()
        val flags = if (name.size == i.name.length) 0 else UTF8_NAME
        val start = at + 30 + name.size
        val pad = if (i.method == STORED) (-start).mod(alignment(i.name)) else 0
        // Version 20 to unpack, up to the length of the name: the same in both headers.
        val same = little(ByteArray(24))
            .putShort(20).putShort(flags.toShort()).putShort(i.method.toShort())
            .putShort(DOS_TIME.toShort()).putShort(DOS_DATE.toShort())
            .putInt(i.crc).putInt(i.packed.toInt()).putInt(i.size.toInt()).putShort(name.size.toShort()).array()
        val central = little(ByteArray(46)).putInt(CENTRAL).putShort(20).put(same)
        central.putInt(38, mode).putInt(42, at.toInt())
        directory.write(central.array())
        directory.write(name)
        data(little(ByteArray(30)).putInt(LOCAL).put(same).putShort(pad.toShort()).array())
        data(name)
        data(ByteArray(pad))
        count++
    }

    fun data(b: ByteArray, n: Int = b.size) {
        out.write(b, 0, n)
        at += n
    }

    fun finish() {
        if (count >= 0xFFFF || at + directory.size() > Int.MAX_VALUE) throw CloneError("the APK is too big")
        directory.writeTo(out)
        val n = count.toShort()
        out.write(little(ByteArray(22)).putInt(END).putInt(0).putShort(n).putShort(n)
            .putInt(directory.size()).putInt(at.toInt()).array())
        out.flush()
    }
}

/**
 * Copies the APK [src] to [dst] without its signature: files in [drop] are left out, those in
 * [blank] emptied, [add] becomes the next classesN.dex. What stays the same is not decompressed.
 * The result is aligned as by `zipalign -p 4`. On failure no [dst] is left.
 */
internal fun writeApk(
    src: File, dst: File, replace: Map<String, ByteArray>, drop: Set<String>, blank: Set<String>, add: ByteArray?,
    progress: (Float) -> Unit, cancelled: () -> Boolean,
) {
    val step = { if (cancelled()) throw CancellationException() }
    ApkZip(src).use { a ->
        val keep = a.items.filter { !isSignature(it.name) && it.name !in drop }
        val total = keep.sumOf { it.packed }.coerceAtLeast(1).toFloat()
        var done = 0L
        try {
            BufferedOutputStream(FileOutputStream(dst), 1 shl 16).use { out ->
                val zip = ZipWriter(out)
                fun changed(name: String, method: Int, data: ByteArray) {
                    val packed = when (method) {
                        STORED -> data
                        DEFLATED -> deflate(data, step)
                        else -> throw CloneError("$name is compressed in an unknown way")
                    }
                    val crc = CRC32().apply { update(data) }.value.toInt()
                    zip.start(ZipItem(name, method, crc, packed.size.toLong(), data.size.toLong(), 0), CHANGED_MODE)
                    zip.data(packed)
                }
                for (i in keep) {
                    step()
                    val new = replace[i.name] ?: if (i.name in blank) ByteArray(0) else null
                    if (new != null) {
                        changed(i.name, i.method, new)
                        done += i.packed
                    } else {
                        zip.start(i, 0)
                        a.raw(i) { b, n ->
                            step()
                            zip.data(b, n)
                            done += n
                            progress(done / total)
                        }
                    }
                }
                for ((name, bytes) in replace) if (name !in a.names) changed(name, if (name.endsWith(".so")) STORED else DEFLATED, bytes)
                if (add != null) {
                    var n = 2
                    while ("classes$n.dex" in a.names) n++
                    changed("classes$n.dex", DEFLATED, add)
                }
                zip.finish()
            }
        } catch (e: Throwable) {
            dst.delete()
            throw e
        }
    }
    progress(1f)
}
