package com.monke.tool

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.Shader
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntSize
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

/** Night leaves behind the pages: drawn once per size, a still picture after that. */
@Composable
internal fun Scene(modifier: Modifier = Modifier) {
    if (!Style.leaves) {
        Box(modifier.fillMaxSize().background(Night))
        return
    }
    val density = LocalDensity.current.density
    var size by remember { mutableStateOf(IntSize.Zero) }
    var picture by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(size, density) {
        if (size.width > 1 && size.height > 1) picture = withContext(Dispatchers.Default) { runCatching { leaves(size, density) }.getOrNull() }
    }
    Box(
        modifier.fillMaxSize().onSizeChanged { size = it }.background(Night).drawBehind {
            picture?.let { drawImage(it, dstSize = IntSize(this.size.width.roundToInt(), this.size.height.roundToInt()), filterQuality = FilterQuality.Low) }
        },
    )
}

/** Where a leaf starts, its length and direction. */
private class Leaf(val x: Float, val y: Float, val length: Float, val angle: Float, val color: Int, val rib: Int)

/** Half the size of the page: soft edges cost nothing that way. */
private fun leaves(size: IntSize, density: Float): ImageBitmap {
    val k = density / 2
    val w = size.width / density
    val h = size.height / density
    val out = Bitmap.createBitmap((w * k).roundToInt().coerceAtLeast(1), (h * k).roundToInt().coerceAtLeast(1), Bitmap.Config.ARGB_8888)
    val canvas = Canvas(out)
    canvas.scale(k, k)
    val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    // An oval light, a little above the middle.
    canvas.save()
    canvas.scale(w, h)
    paint.shader = RadialGradient(0.5f, 0.35f, 0.8f, 0xFF2C1F66.toInt(), 0xFF0D0A22.toInt(), Shader.TileMode.CLAMP)
    canvas.drawRect(0f, 0f, 1f, 1f, paint)
    canvas.restore()
    paint.shader = null
    // Narrow pages get smaller leaves, so the middle stays empty.
    val f = (min(w, h * 1.8f) / 900f).coerceIn(0.5f, 1.2f)
    val dark = 0xFF1B1440.toInt() to 0xFF2B2160.toInt()
    val mid = 0xFF17113A.toInt() to 0xFF282057.toInt()
    val high = 0xFF1F1748.toInt() to 0xFF30256A.toInt()
    fun leaf(x: Float, y: Float, length: Float, angle: Float, c: Pair<Int, Int>) = Leaf(x, y, length * f, angle, c.first, c.second)
    listOf(
        leaf(-30f, h + 20, 430f, -58f, dark), leaf(80 * f, h + 50, 390f, -28f, high), leaf(-60f, h - 60, 360f, -14f, mid),
        leaf(w + 30, -40f, 420f, 128f, dark), leaf(w + 50, 90f, 400f, 160f, high), leaf(w - 90 * f, -60f, 330f, 104f, mid),
        leaf(w + 20, h + 40, 300f, -128f, 0xFF191239.toInt() to 0xFF281E58.toInt()), leaf(-40f, -50f, 260f, 48f, 0xFF150F33.toInt() to 0xFF231B4D.toInt()),
    ).forEach { draw(canvas, paint, it) }
    return out.asImageBitmap()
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
