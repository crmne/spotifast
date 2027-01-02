package rocks.spotifast.tv.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.util.LruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** Cover pictures: a few megabytes in memory, more on disk, four loads at a time. */
object Covers {
    private const val DISK_BYTES = 64L * 1024 * 1024
    private const val BLUR = 32
    private lateinit var directory: File
    private val memory = object : LruCache<String, Bitmap>((Runtime.getRuntime().maxMemory() / 5).toInt()) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    private val loads = Dispatchers.IO.limitedParallelism(4)

    fun open(context: Context) {
        directory = File(context.cacheDir, "covers").apply { mkdirs() }
        Thread(::trim, "covers").start()
    }

    private fun trim() {
        var room = DISK_BYTES
        directory.listFiles().orEmpty().sortedByDescending { it.lastModified() }.forEach {
            room -= it.length()
            if (room < 0) it.delete()
        }
    }

    fun clear() {
        memory.evictAll()
        directory.listFiles().orEmpty().forEach { it.delete() }
    }

    fun cached(url: String?, pixels: Int): Bitmap? = url?.let { memory["$it@${bucket(pixels)}"] }

    /** A cover at least [pixels] wide where Spotify has one that large. */
    suspend fun load(url: String, pixels: Int): Bitmap? = cached(url, pixels) ?: withContext(loads) {
        cached(url, pixels) ?: read(url, bucket(pixels))?.also { memory.put("$url@${bucket(pixels)}", it) }
    }

    private fun bucket(pixels: Int) = when {
        pixels <= 128 -> 128
        pixels <= 320 -> 320
        else -> 640
    }

    private fun read(url: String, pixels: Int): Bitmap? {
        if (url.startsWith("demo://")) return drawn(url.removePrefix("demo://").toIntOrNull() ?: 0, pixels)
        return try {
            val bytes = bytes(url)
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            var sample = 1
            while (bounds.outWidth / (sample * 2) >= pixels) sample *= 2
            val options = BitmapFactory.Options().apply {
                inSampleSize = sample
                // Half the memory; covers show no banding at this distance.
                inPreferredConfig = Bitmap.Config.RGB_565
            }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
        } catch (_: IOException) {
            null
        }
    }

    private fun bytes(url: String): ByteArray {
        val digest = MessageDigest.getInstance("SHA-1").digest(url.toByteArray())
        val file = File(directory, digest.joinToString("") { "%02x".format(it) })
        if (file.exists()) {
            file.setLastModified(System.currentTimeMillis())
            return file.readBytes()
        }
        val connection = URL(url).openConnection() as HttpURLConnection
        connection.connectTimeout = 10_000
        connection.readTimeout = 15_000
        try {
            val bytes = connection.inputStream.use { it.readBytes() }
            val temporary = File.createTempFile("new", null, directory)
            temporary.writeBytes(bytes)
            temporary.renameTo(file)
            return bytes
        } finally {
            connection.disconnect()
        }
    }

    /**
     * The cover blurred for a backdrop. Android blurs on its own only from
     * version 12; a tiny copy smoothed once and stretched costs nothing per
     * frame and looks the same behind text.
     */
    suspend fun blurred(url: String): Bitmap? = memory["$url#blur"] ?: withContext(loads) {
        val small = (load(url, 128) ?: return@withContext null).let { Bitmap.createScaledBitmap(it, BLUR, BLUR, true) }
        val pixels = IntArray(BLUR * BLUR)
        small.getPixels(pixels, 0, BLUR, 0, 0, BLUR, BLUR)
        repeat(3) { box(pixels, 1) }
        repeat(3) { box(pixels, BLUR) }
        val soft = Bitmap.createBitmap(pixels, BLUR, BLUR, Bitmap.Config.ARGB_8888)
        // Two gentle steps hide the grid one big stretch would show.
        Bitmap.createScaledBitmap(Bitmap.createScaledBitmap(soft, 96, 96, true), 256, 256, true)
            .also { memory.put("$url#blur", it) }
    }

    /** Averages each pixel with its neighbours [step] apart: 1 for rows, the width for columns. */
    private fun box(pixels: IntArray, step: Int) {
        val from = pixels.copyOf()
        for (index in pixels.indices) {
            val place = if (step == 1) index % BLUR else index / BLUR
            var red = 0
            var green = 0
            var blue = 0
            for (offset in -2..2) {
                val near = from[index + ((place + offset).coerceIn(0, BLUR - 1) - place) * step]
                red += near shr 16 and 255
                green += near shr 8 and 255
                blue += near and 255
            }
            pixels[index] = (255 shl 24) or (red / 5 shl 16) or (green / 5 shl 8) or blue / 5
        }
    }

    /** The cover's strongest colour as hue, saturation and value, or null for a grey one. */
    suspend fun tint(url: String): FloatArray? = withContext(loads) {
        val small = (load(url, 128) ?: return@withContext null).let { Bitmap.createScaledBitmap(it, 24, 24, true) }
        val pixels = IntArray(24 * 24)
        small.getPixels(pixels, 0, 24, 0, 0, 24, 24)
        strongest(pixels)
    }

    /** A made-up cover for the demo. */
    private fun drawn(seed: Int, size: Int): Bitmap {
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        val hue = seed * 47f % 360
        fun color(shift: Float, saturation: Float, value: Float) =
            android.graphics.Color.HSVToColor(floatArrayOf((hue + shift) % 360, saturation, value))
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        val side = size.toFloat()
        paint.shader = LinearGradient(0f, 0f, side, side, color(0f, .75f, .85f), color(70f, .8f, .35f), Shader.TileMode.CLAMP)
        canvas.drawRect(0f, 0f, side, side, paint)
        paint.shader = null
        for (ring in 0..3) {
            paint.color = color(150f + ring * 20, .5f, .95f - ring * .15f)
            paint.alpha = 190
            val x = side * (.25f + (seed * 31 + ring * 23) % 50 / 100f)
            val y = side * (.25f + (seed * 17 + ring * 37) % 50 / 100f)
            if ((seed + ring) % 2 == 0) {
                canvas.drawCircle(x, y, side * (.28f - ring * .06f), paint)
            } else {
                canvas.drawRect(x - side * .2f, y - side * .05f, x + side * .25f, y + side * (.16f - ring * .03f), paint)
            }
        }
        return bitmap
    }
}

/** The average of the most colourful twelfth of the hue circle among [pixels]. */
fun strongest(pixels: IntArray): FloatArray? {
    val weights = FloatArray(12)
    val sums = Array(12) { FloatArray(3) }
    val hsv = FloatArray(3)
    for (pixel in pixels) {
        toHsv(pixel, hsv)
        val weight = hsv[1] * hsv[1] * hsv[2]
        if (hsv[1] < .2f || hsv[2] < .15f) continue
        val slot = (hsv[0] / 30).toInt().coerceIn(0, 11)
        weights[slot] += weight
        for (part in 0..2) sums[slot][part] += hsv[part] * weight
    }
    val best = weights.indices.maxBy { weights[it] }
    if (weights[best] < pixels.size * .01f) return null
    return FloatArray(3) { sums[best][it] / weights[best] }
}

private fun toHsv(pixel: Int, out: FloatArray) {
    val red = (pixel shr 16 and 255) / 255f
    val green = (pixel shr 8 and 255) / 255f
    val blue = (pixel and 255) / 255f
    val most = maxOf(red, green, blue)
    val range = most - minOf(red, green, blue)
    val hue = when {
        range == 0f -> 0f
        most == red -> 60 * ((green - blue) / range)
        most == green -> 60 * ((blue - red) / range + 2)
        else -> 60 * ((red - green) / range + 4)
    }
    out[0] = (hue + 360) % 360
    out[1] = if (most == 0f) 0f else range / most
    out[2] = most
}
