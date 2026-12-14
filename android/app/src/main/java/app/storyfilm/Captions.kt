package app.storyfilm

import android.graphics.Bitmap
import android.graphics.BlurMaskFilter
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.os.Build
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.util.Locale

/**
 * Draws film captions with Android's own text engine and the phone's
 * fonts. Android shapes Malayalam and Hindi properly (conjuncts, vowel
 * signs, chillu letters), which is why captions are drawn here and not
 * in Rust.
 */
object Captions {
    private const val MAX_LINES = 3

    /**
     * {"text", "lang", "max_width", "font_px", "out"}: writes RGBA bytes
     * (premultiplied alpha, rows top to bottom) to "out".
     * → {"width", "height"}.
     */
    fun paint(args: JSONObject): JSONObject {
        val text = args.getString("text").trim()
        val maxWidth = args.getInt("max_width")
        val fontPx = args.getInt("font_px").toFloat()
        val fill = paintFor(args.getString("lang"), fontPx)
        val layout = layout(text, fill, maxWidth)
        // Room around the letters for the outline and the soft shadow.
        val pad = (fontPx * 0.25f).toInt() + 2
        var lineWidth = 0f
        for (i in 0 until layout.lineCount) lineWidth = maxOf(lineWidth, layout.getLineWidth(i))
        val width = minOf(maxWidth, kotlin.math.ceil(lineWidth).toInt()) + 2 * pad
        val height = layout.height + 2 * pad
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.translate(pad + (width - 2 * pad - layout.width) / 2f, pad.toFloat())

        // 1. Soft dark shadow, 2. dark outline, 3. white letters.
        val shadow = TextPaint(fill).apply {
            color = Color.argb(150, 0, 0, 0)
            style = Paint.Style.FILL_AND_STROKE
            strokeWidth = fontPx * 0.2f
            maskFilter = BlurMaskFilter(fontPx * 0.18f, BlurMaskFilter.Blur.NORMAL)
        }
        val outline = TextPaint(fill).apply {
            color = Color.argb(235, 10, 10, 10)
            style = Paint.Style.STROKE
            strokeWidth = fontPx * 0.12f
            strokeJoin = Paint.Join.ROUND
        }
        layout(text, shadow, maxWidth).draw(canvas)
        layout(text, outline, maxWidth).draw(canvas)
        layout.draw(canvas)

        val bytes = ByteBuffer.allocate(width * height * 4)
        bitmap.copyPixelsToBuffer(bytes)
        bitmap.recycle()
        val out = File(args.getString("out"))
        out.parentFile?.mkdirs()
        out.writeBytes(bytes.array())
        return JSONObject().put("width", width).put("height", height)
    }

    private fun paintFor(lang: String, fontPx: Float) = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = fontPx
        typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
        // The language picks the right system font for its letters.
        textLocale = Locale.forLanguageTag(lang)
    }

    private fun layout(text: String, paint: TextPaint, width: Int): StaticLayout =
        StaticLayout.Builder.obtain(text, 0, text.length, paint, width)
            .setAlignment(Layout.Alignment.ALIGN_CENTER)
            .setMaxLines(MAX_LINES)
            .setEllipsize(TextUtils.TruncateAt.END)
            .setIncludePad(true)
            .setLineSpacing(0f, 1.05f)
            .build()

    /**
     * Proof that this phone can write each caption language properly:
     * the fonts have the letters, and joined letters (conjuncts) really
     * join. Used by the emulator test and shown in Copy results.
     */
    fun check(): JSONObject {
        val o = JSONObject()
        val paint = paintFor("en", 40f)
        val samples = mapOf(
            "ml" to Triple("മ", "ക്ഷ", "ക്‌ഷ"),
            "hi" to Triple("क", "क्ष", "क्‌ष"),
            "en" to Triple("E", "fi", "f‌i"),
        )
        for ((lang, s) in samples) {
            paint.textLocale = Locale.forLanguageTag(lang)
            // hasGlyph takes one letter (one grapheme).
            val (letter, joined, apart) = s
            // A conjunct is narrower than the same letters kept apart.
            val joinedWidth = paint.measureText(joined)
            val apartWidth = paint.measureText(apart)
            o.put(
                lang,
                JSONObject()
                    .put("has_letters", paint.hasGlyph(letter))
                    .put("joined_width", joinedWidth.toDouble())
                    .put("apart_width", apartWidth.toDouble())
                    .put("joins", lang == "en" || joinedWidth < apartWidth * 0.95f),
            )
        }
        o.put("android_sdk", Build.VERSION.SDK_INT)
        return o
    }
}
