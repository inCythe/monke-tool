package com.monke.tool

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.RadialGradient
import android.graphics.Rect
import android.graphics.Shader
import android.graphics.Typeface
import java.io.ByteArrayOutputStream
import kotlin.math.PI
import kotlin.math.max
import kotlin.math.min
import kotlin.math.round
import kotlin.math.roundToInt
import kotlin.math.sin

// An adaptive icon is 108 units wide, of which the launcher shows the middle 72,
// cut to a circle at the tightest. Drawn large, then made smaller.
private const val UNIT = 10
private const val SIDE = 108 * UNIT
private const val SEEN = 72 * UNIT
private const val LOGO = 50 * UNIT
private const val MIDDLE = SIDE / 2f
private val DOT = Color.rgb(255, 77, 77)
private val ICON_FILE = Regex("""res/mipmap-\w+/ic_launcher(|_round|_background|_foreground)\.png""")
private val ICON_KINDS = setOf("", "_round", "_background", "_foreground")
private val PNG_START = byteArrayOf(-119, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82)

/**
 * The clones' app icon: the Astral logo with the clone's number in a dot.
 * [logo] (white on dark) is only read here, so the caller may recycle it
 * afterwards. Not for the main thread, nor for two threads at once.
 */
internal class CloneIconMaker(logo: Bitmap) : CloneIcons {
    private val shape = logoShape(logo)

    /** The background has no number, so its files (by size) are the same for every clone. */
    private val backgrounds = HashMap<Int, ByteArray>()

    override fun replacements(names: List<String>, read: (String) -> ByteArray, number: Int): Map<String, ByteArray> {
        val kinds = names.mapNotNull { name -> ICON_FILE.matchEntire(name)?.let { name to it.groupValues[1] } }.toMap()
        if (kinds.values.toSet() != ICON_KINDS) return emptyMap()
        val widths = kinds.keys.associateWith { pngWidth(it, read(it)) }
        fun sizes(kind: String) = widths.filterKeys { kinds[it] == kind }.values.toSet()

        val missing = sizes("_background") - backgrounds.keys
        if (missing.isNotEmpty()) background().use { backgrounds += pngs(it, missing) }
        val made = foreground(number).use { front ->
            mapOf(
                "_background" to backgrounds,
                "_foreground" to pngs(front, sizes("_foreground")),
                "" to whole(front, SEEN * 0.24f).use { pngs(it, sizes("")) },
                "_round" to whole(front, SEEN / 2f).use { pngs(it, sizes("_round")) },
            )
        }
        return widths.mapValues { (name, width) -> made.getValue(kinds.getValue(name)).getValue(width) }
    }

    private fun pngs(art: Bitmap, sizes: Set<Int>) = sizes.associateWith { png(art, it) }

    private fun background(): Bitmap = canvas(SIDE) { it.drawPaint(night(MIDDLE)) }

    private fun foreground(number: Int): Bitmap = canvas(SIDE) { c ->
        val text = number.toString()
        // The dot touches neither a circle nor a square cut; two digits make it a pill.
        val r = 9.5f * UNIT
        val gap = 2f * UNIT
        val extra = 5f * UNIT * (text.length - 1)
        val right = MIDDLE + 26.5f * UNIT - extra * 0.3f
        val left = right - 2 * r - extra
        val cy = MIDDLE - 17.5f * UNIT
        c.drawBitmap(shape, ((SIDE - shape.width) / 2).toFloat(), ((SIDE - shape.height) / 2).toFloat(), null)
        // Pillow draws the last pixel of a box too, hence the + 1.
        c.drawRoundRect(left - gap, cy - r - gap, right + gap + 1, cy + r + gap + 1, r + gap, r + gap, eraser())
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        paint.color = DOT
        c.drawRoundRect(left, cy - r, right + 1, cy + r + 1, r, r, paint)
        // Centre the digits themselves, not the line they stand on.
        paint.color = Color.WHITE
        paint.typeface = Typeface.DEFAULT_BOLD
        paint.textSize = 14.5f * UNIT
        val b = Rect()
        paint.getTextBounds(text, 0, text.length, b)
        c.drawText(text, (left + right - b.left - b.right) / 2f, cy - (b.top + b.bottom) / 2f, paint)
    }

    /** For places that don't cut the icon themselves. */
    private fun whole(front: Bitmap, corner: Float): Bitmap = canvas(SEEN) { c ->
        val edge = (SIDE - SEEN) / 2f
        val side = SEEN.toFloat()
        c.drawPaint(night(side / 2))
        c.drawBitmap(front, -edge, -edge, null)
        val outside = Path()
        outside.fillType = Path.FillType.EVEN_ODD
        outside.addRect(0f, 0f, side, side, Path.Direction.CW)
        outside.addRoundRect(0f, 0f, side, side, corner, corner, Path.Direction.CW)
        c.drawPath(outside, eraser())
    }
}

/** The dark blue behind the logo, lightest at [middle]. */
private fun night(middle: Float) = Paint().apply {
    shader = RadialGradient(middle, middle, 46f * UNIT, Color.rgb(18, 42, 98), Color.rgb(7, 12, 30), Shader.TileMode.CLAMP)
}

private fun eraser() = Paint(Paint.ANTI_ALIAS_FLAG).apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.CLEAR) }

private fun canvas(side: Int, draw: (Canvas) -> Unit): Bitmap {
    val out = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
    draw(Canvas(out))
    return out
}

private inline fun <T> Bitmap.use(block: (Bitmap) -> T): T = try { block(this) } finally { recycle() }

/** The white shape on its own, as large as it is drawn; its dark background is left out. */
private fun logoShape(logo: Bitmap): Bitmap {
    val w = logo.width
    val line = IntArray(w)
    fun alphas(y: Int) {
        logo.getPixels(line, 0, w, 0, y, w, 1)
        for (x in 0 until w) line[x] = round((Color.red(line[x]) - 45) * 255 / 190.0).toInt().coerceIn(0, 255)
    }
    var left = w; var right = -1; var top = -1; var bottom = -1
    for (y in 0 until logo.height) {
        alphas(y)
        val first = line.indexOfFirst { it > 0 }
        if (first < 0) continue
        left = min(left, first)
        right = max(right, line.indexOfLast { it > 0 })
        if (top < 0) top = y
        bottom = y
    }
    if (right < 0) throw CloneError("The picture for the clones' icon is empty.")
    val cutW = right - left + 1
    val cutH = bottom - top + 1
    val scale = LOGO / max(cutW, cutH).toDouble()
    val toW = max(1, (cutW * scale).roundToInt())
    val toH = max(1, (cutH * scale).roundToInt())
    // White with alpha a is a in all four bytes.
    val out = resample(cutW, cutH, toW, toH) { y, to ->
        alphas(top + y)
        for (x in 0 until cutW) to[x] = line[left + x] * 0x01010101
    }
    for (i in out.indices) out[i] = out[i] or 0xffffff
    return Bitmap.createBitmap(out, toW, toH, Bitmap.Config.ARGB_8888)
}

private fun png(art: Bitmap, size: Int): ByteArray {
    val side = art.width
    val pixels = resample(side, side, size, size) { y, to ->
        art.getPixels(to, 0, side, 0, y, side, 1)
        for (x in 0 until side) to[x] = premultiplied(to[x])
    }
    for (i in pixels.indices) pixels[i] = straight(pixels[i])
    val out = ByteArrayOutputStream()
    val ok = Bitmap.createBitmap(pixels, size, size, Bitmap.Config.ARGB_8888)
        .use { it.compress(Bitmap.CompressFormat.PNG, 100, out) }
    if (!ok) throw CloneError("Android could not write the clone's icon.")
    return out.toByteArray()
}

private fun pngWidth(name: String, png: ByteArray): Int {
    if (png.size < 24 || PNG_START.indices.any { png[it] != PNG_START[it] }) throw CloneError("$name in the APK is damaged.")
    val width = (16..19).fold(0L) { n, i -> n shl 8 or (png[i].toLong() and 255) }
    if (width !in 1..SIDE) throw CloneError("$name in the APK has an impossible size: $width.")
    return width.toInt()
}

private fun premultiplied(c: Int): Int {
    val a = c ushr 24
    fun part(shift: Int) = ((c ushr shift and 255) * a + 127) / 255 shl shift
    return a shl 24 or part(16) or part(8) or part(0)
}

private fun straight(c: Int): Int {
    val a = c ushr 24
    if (a == 0) return 0
    fun part(shift: Int) = min(255, ((c ushr shift and 255) * 255 + a / 2) / a) shl shift
    return a shl 24 or part(16) or part(8) or part(0)
}

/**
 * Lanczos, computed like Pillow does. Android's own scaling looks at four
 * pixels only, which makes small icons ragged. [row] fills in line y of the
 * original; the colours must be premultiplied, here and in the result.
 */
internal fun resample(w: Int, h: Int, toW: Int, toH: Int, row: (y: Int, to: IntArray) -> Unit): IntArray {
    val across = Weights(w, toW)
    val down = Weights(h, toH)
    val line = IntArray(w)
    val narrow = IntArray(toW * h)
    for (y in 0 until h) {
        row(y, line)
        for (x in 0 until toW) narrow[y * toW + x] = mix(line, across.first[x], 1, across.parts[x])
    }
    return IntArray(toW * toH) { i ->
        val y = i / toW
        mix(narrow, down.first[y] * toW + i % toW, toW, down.parts[y])
    }
}

private const val ONE = 1 shl 22

/** For each new pixel: the first old one it is made of, and how much of each from there on. */
private class Weights(from: Int, to: Int) {
    val first = IntArray(to)
    val parts: Array<IntArray>

    init {
        val scale = from / to.toDouble()
        val wide = max(1.0, scale)
        parts = Array(to) { i ->
            val middle = (i + 0.5) * scale
            val start = max(0, (middle - 3 * wide + 0.5).toInt())
            val end = min(from, (middle + 3 * wide + 0.5).toInt())
            first[i] = start
            val share = DoubleArray(end - start) { lanczos((start + it + 0.5 - middle) / wide) }
            val sum = share.sum()
            IntArray(share.size) { (share[it] / sum * ONE).roundToInt() }
        }
    }

    private fun lanczos(x: Double) = if (x <= -3 || x >= 3) 0.0 else sinc(x) * sinc(x / 3)
    private fun sinc(x: Double) = if (x == 0.0) 1.0 else sin(x * PI) / (x * PI)
}

private fun mix(from: IntArray, start: Int, step: Int, parts: IntArray): Int {
    var a = ONE / 2; var r = a; var g = a; var b = a
    var at = start
    for (part in parts) {
        val c = from[at]
        a += (c ushr 24) * part
        r += (c ushr 16 and 255) * part
        g += (c ushr 8 and 255) * part
        b += (c and 255) * part
        at += step
    }
    // Lanczos can overshoot; a colour above its alpha is not a colour.
    a = (a shr 22).coerceIn(0, 255)
    return a shl 24 or ((r shr 22).coerceIn(0, a) shl 16) or ((g shr 22).coerceIn(0, a) shl 8) or (b shr 22).coerceIn(0, a)
}
