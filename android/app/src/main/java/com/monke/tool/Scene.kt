package com.monke.tool

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.Shader
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import java.io.File
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.random.Random
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What can be behind the pages. */
internal enum class Backdrop(val key: String, val label: String) {
    Logo("logo", "Monke"),
    Leaves("leaves", "Leaves"),
    Stars("stars", "Stars"),
    Waves("waves", "Waves"),
    Hills("hills", "Hills"),
    Bubbles("bubbles", "Bubbles"),
    Squares("squares", "Squares"),
    Glow("glow", "Glow"),
    Plain("plain", "Plain"),
    Picture("picture", "My picture"),
}

/** The scene behind the pages: drawn once per size and look, a still picture after that. */
@Composable
internal fun Scene(modifier: Modifier = Modifier) {
    val skin = Style.skin
    if (skin.backdrop == Backdrop.Plain) {
        Box(modifier.fillMaxSize().background(Night))
        return
    }
    val files = LocalContext.current.filesDir
    val density = LocalDensity.current.density
    var size by remember { mutableStateOf(IntSize.Zero) }
    var picture by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(size, density, skin.backdrop, skin.ground, skin.picture) {
        if (size.width > 1 && size.height > 1) picture = withContext(Dispatchers.Default) {
            runCatching {
                if (skin.backdrop == Backdrop.Picture) ownPicture(files)?.asImageBitmap() else scene(skin.backdrop, skin.ground, size, density)
            }.getOrNull()
        }
    }
    Box(
        modifier.fillMaxSize().onSizeChanged { size = it }.background(Night).drawBehind {
            val p = picture ?: return@drawBehind
            // Fills the page; what sticks out is cut off evenly.
            val k = maxOf(this.size.width / p.width, this.size.height / p.height)
            val w = (p.width * k).roundToInt()
            val h = (p.height * k).roundToInt()
            clipRect {
                drawImage(p, dstOffset = IntOffset((this.size.width.roundToInt() - w) / 2, (this.size.height.roundToInt() - h) / 2), dstSize = IntSize(w, h), filterQuality = FilterQuality.Low)
            }
            if (Style.skin.backdrop == Backdrop.Picture) drawRect(Night.copy(alpha = Style.skin.dim / 100f))
        },
    )
}

/** Drawn once while Monke runs, so the Look page opens with all of them. Main thread. */
private val samples = HashMap<Pair<Backdrop, Ground>, ImageBitmap>()

/** A small one of [skin]'s backgrounds, to choose from. */
@Composable
internal fun SceneSample(skin: Skin, round: Dp) {
    val which = skin.backdrop to skin.ground
    var picture by remember(which) { mutableStateOf(samples[which]) }
    LaunchedEffect(which) {
        // Drawn as for a page and made small, so it looks the same.
        if (picture == null) picture = withContext(Dispatchers.Default) { runCatching { scene(which.first, which.second, IntSize(560, 316), 1f) }.getOrNull() }
            ?.also { samples[which] = it }
    }
    Box(
        Modifier.fillMaxSize().clip(RoundedCornerShape(round)).background(skin.ground.night).drawBehind {
            picture?.let { drawImage(it, dstSize = IntSize(size.width.roundToInt(), size.height.roundToInt()), filterQuality = FilterQuality.Medium) }
        },
    )
}

private const val OWN = "background.jpg"

private fun ownPicture(files: File): Bitmap? = BitmapFactory.decodeFile(File(files, OWN).path)

/** Keeps a copy of the chosen picture, no larger than a screen needs. Not on the main thread. */
internal fun keepPicture(ctx: Context, from: Uri) {
    fun <T> read(use: (java.io.InputStream) -> T): T = (ctx.contentResolver.openInputStream(from) ?: error("the picture can’t be read")).use(use)
    val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    read { BitmapFactory.decodeStream(it, null, o) }
    if (o.outWidth <= 0 || o.outHeight <= 0) error("this is not a picture Android can show")
    o.inJustDecodeBounds = false
    o.inSampleSize = 1
    while (maxOf(o.outWidth, o.outHeight) / o.inSampleSize > 2_400) o.inSampleSize *= 2
    val b = read { BitmapFactory.decodeStream(it, null, o) } ?: error("this is not a picture Android can show")
    val new = File(ctx.filesDir, "$OWN.new")
    try {
        new.outputStream().use { if (!b.compress(Bitmap.CompressFormat.JPEG, 88, it)) error("the picture can’t be saved") }
        if (!new.renameTo(File(ctx.filesDir, OWN))) error("the picture can’t be saved")
    } finally {
        new.delete()
        b.recycle()
    }
}

/** Where a leaf starts, its length and direction. */
private class Leaf(val x: Float, val y: Float, val length: Float, val angle: Float, val color: Int, val rib: Int)

/** Half the size of the page: soft edges cost nothing that way. */
private fun scene(what: Backdrop, ground: Ground, size: IntSize, density: Float): ImageBitmap {
    val k = density / 2
    val w = size.width / density
    val h = size.height / density
    val out = Bitmap.createBitmap((w * k).roundToInt().coerceAtLeast(1), (h * k).roundToInt().coerceAtLeast(1), Bitmap.Config.ARGB_8888)
    val canvas = Canvas(out)
    canvas.scale(k, k)
    val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    fun shade(l: Float) = ground.shade(0.45f, l * 0.8f).toArgb()
    if (what == Backdrop.Logo) {
        canvas.drawColor(ground.night.toArgb())
        logo(canvas, paint, ground.art.toArgb(), w, h)
        return out.asImageBitmap()
    }
    // An oval light, a little above the middle.
    canvas.save()
    canvas.scale(w, h)
    paint.shader = RadialGradient(0.5f, 0.35f, 0.8f, shade(0.26f), ground.night.toArgb(), Shader.TileMode.CLAMP)
    canvas.drawRect(0f, 0f, 1f, 1f, paint)
    canvas.restore()
    paint.shader = null
    // Always the same picture for the same page.
    val dice = Random(7)
    when (what) {
        Backdrop.Leaves -> leaves(w, h, ::shade).forEach { draw(canvas, paint, it) }
        Backdrop.Stars -> repeat((w * h / 2_600).toInt().coerceAtMost(500)) {
            val big = dice.nextInt(14) == 0
            paint.color = ground.shade(0.5f, 0.85f).toArgb()
            if (ground == Ground.Black) paint.color = 0xFFDDDDEE.toInt()
            paint.alpha = 40 + dice.nextInt(if (big) 170 else 110)
            canvas.drawCircle(dice.nextFloat() * w, dice.nextFloat() * h, if (big) 1.7f else 0.5f + dice.nextFloat() * 0.6f, paint)
        }
        Backdrop.Waves -> for (i in 0..4) {
            val top = h * (0.5f + i * 0.11f)
            paint.color = shade(0.2f - i * 0.022f)
            canvas.drawPath(hill(w, h, top, 16f + i * 3, 260f + i * 40, i * 1.9f), paint)
        }
        Backdrop.Hills -> for (i in 0..3) {
            val top = h * (0.42f + i * 0.15f)
            paint.color = shade(0.215f - i * 0.03f)
            canvas.drawPath(hill(w, h, top, 62f - i * 8, 620f - i * 90, 0.8f + i * 2.3f), paint)
        }
        Backdrop.Bubbles -> repeat(26) {
            val r = 14f + dice.nextFloat() * dice.nextFloat() * 120
            val x = dice.nextFloat() * w
            val y = dice.nextFloat() * h
            paint.style = Paint.Style.FILL
            paint.color = shade(0.23f)
            paint.alpha = 90
            canvas.drawCircle(x, y, r, paint)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 1.4f
            paint.color = shade(0.36f)
            paint.alpha = 110
            canvas.drawCircle(x, y, r, paint)
        }
        Backdrop.Squares -> {
            paint.color = shade(0.3f)
            paint.alpha = 110
            paint.strokeWidth = 1f
            val step = 36f
            var x = step / 2
            while (x < w) { canvas.drawLine(x, 0f, x, h, paint); x += step }
            var y = step / 2
            while (y < h) { canvas.drawLine(0f, y, w, y, paint); y += step }
            repeat(18) {
                paint.color = shade(0.27f)
                paint.alpha = 60 + dice.nextInt(90)
                val cx = step / 2 + step * dice.nextInt((w / step).toInt().coerceAtLeast(1))
                val cy = step / 2 + step * dice.nextInt((h / step).toInt().coerceAtLeast(1))
                canvas.drawRect(cx, cy, cx + step, cy + step, paint)
            }
        }
        else -> Unit
    }
    return out.asImageBitmap()
}

/** The M of the logo, so large that only its legs are seen. */
private fun logo(canvas: Canvas, paint: Paint, color: Int, w: Float, h: Float) {
    val k = maxOf(w / 96, h / 90)
    paint.style = Paint.Style.STROKE
    paint.strokeCap = Paint.Cap.ROUND
    paint.strokeWidth = 9f
    paint.color = color
    canvas.translate(w / 2 - 54 * k, h / 2 - 77 * k)
    canvas.scale(k, k)
    canvas.drawPath(androidx.core.graphics.PathParser.createPathFromPathData(LOGO_M), paint)
}

/** Everything below a wavy line around [top]. */
private fun hill(w: Float, h: Float, top: Float, high: Float, long: Float, shift: Float) = Path().apply {
    moveTo(0f, h)
    var x = 0f
    while (x <= w + 8) {
        lineTo(x, top + high * sin(x / long * 2 * PI + shift).toFloat() + high * 0.35f * sin(x / long * 4.6 * PI + shift * 2).toFloat())
        x += 8
    }
    lineTo(w + 8, h)
    close()
}

private fun leaves(w: Float, h: Float, shade: (Float) -> Int): List<Leaf> {
    // Narrow pages get smaller leaves, so the middle stays empty.
    val f = (min(w, h * 1.8f) / 900f).coerceIn(0.5f, 1.2f)
    val dark = shade(0.165f) to shade(0.255f)
    val mid = shade(0.147f) to shade(0.233f)
    val high = shade(0.186f) to shade(0.28f)
    fun leaf(x: Float, y: Float, length: Float, angle: Float, c: Pair<Int, Int>) = Leaf(x, y, length * f, angle, c.first, c.second)
    return listOf(
        leaf(-30f, h + 20, 430f, -58f, dark), leaf(80 * f, h + 50, 390f, -28f, high), leaf(-60f, h - 60, 360f, -14f, mid),
        leaf(w + 30, -40f, 420f, 128f, dark), leaf(w + 50, 90f, 400f, 160f, high), leaf(w - 90 * f, -60f, 330f, 104f, mid),
        leaf(w + 20, h + 40, 300f, -128f, mid), leaf(-40f, -50f, 260f, 48f, shade(0.13f) to shade(0.21f)),
    )
}

private fun draw(canvas: Canvas, paint: Paint, leaf: Leaf) {
    val l = leaf.length
    val h = l * 0.2125f
    val shape = Path().apply {
        cubicTo(l * 0.12f, -h, l * 0.62f, -h * 1.15f, l, 0f)
        cubicTo(l * 0.62f, h * 1.15f, l * 0.12f, h, 0f, 0f)
        close()
    }
    // Slits the wind has torn.
    val slits = Path()
    for ((t, side) in listOf(0.28f to -1, 0.55f to 1, 0.42f to 1, 0.62f to -1)) {
        slits.moveTo(l * (t + 0.075f), side * h * 0.42f)
        slits.lineTo(l * (t + 0.12f), side * h * 1.1f)
        slits.lineTo(l * (t + 0.145f), side * h * 1.1f)
        slits.close()
    }
    shape.op(slits, Path.Op.DIFFERENCE)
    canvas.save()
    canvas.translate(leaf.x, leaf.y)
    canvas.rotate(leaf.angle)
    paint.style = Paint.Style.FILL
    paint.color = leaf.color
    canvas.drawPath(shape, paint)
    canvas.clipPath(shape)
    paint.style = Paint.Style.STROKE
    paint.color = leaf.rib
    paint.strokeWidth = 3f
    canvas.drawLine(0f, 0f, l * 0.97f, 0f, paint)
    paint.strokeWidth = 1.3f
    paint.alpha = 140
    val vein = Path()
    for (i in 1..7) for (side in intArrayOf(-1, 1)) {
        val t = i / 10f
        vein.moveTo(l * t, 0f)
        vein.quadTo(l * (t + 0.05f), side * h * 0.45f, l * (t + 0.13f), side * h * 0.8f * sin(PI * (t + 0.12)).toFloat())
    }
    canvas.drawPath(vein, paint)
    canvas.restore()
}
