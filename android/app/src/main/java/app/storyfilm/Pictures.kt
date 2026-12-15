package app.storyfilm

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.graphics.Paint
import android.graphics.PointF
import android.graphics.Rect
import android.media.FaceDetector
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Lets the person pick pictures from the gallery (Android's photo picker:
 * no permission needed, and the app sees only the chosen pictures).
 * Each picture is turned upright, scaled to cover a 1280×720 frame and
 * saved in the app's own picture format (SFIM) for Rust.
 */
object Pictures {
    const val REQUEST = 4101
    private const val FRAME_W = 1280
    private const val FRAME_H = 720

    private val lock = Any()
    private var state = "idle"
    private var files = JSONArray()
    private var error: String? = null
    private var dir: File? = null

    /** {"dir", "max"}: opens the picker. Poll [status] for the result. */
    fun pick(app: StoryFilmApp, args: JSONObject): Boolean {
        val activity = app.currentActivity() ?: throw IllegalStateException("open StoryFilm first")
        val max = args.optInt("max", 6).coerceAtLeast(1)
        synchronized(lock) {
            state = "picking"
            files = JSONArray()
            error = null
            dir = File(args.getString("dir"))
        }
        activity.runOnUiThread {
            try {
                activity.startActivityForResult(intent(max), REQUEST)
            } catch (t: Throwable) {
                fail("The gallery did not open: ${t.message}")
            }
        }
        return true
    }

    private fun intent(max: Int): Intent =
        if (Build.VERSION.SDK_INT >= 33) {
            Intent(MediaStore.ACTION_PICK_IMAGES).apply {
                type = "image/*"
                val limit = minOf(max, MediaStore.getPickImagesMaxLimit())
                if (limit > 1) putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, limit)
            }
        } else {
            Intent(Intent.ACTION_GET_CONTENT).apply {
                type = "image/*"
                addCategory(Intent.CATEGORY_OPENABLE)
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, max > 1)
            }
        }

    fun status(): JSONObject = synchronized(lock) {
        JSONObject().put("state", state).put("files", files).put("error", error ?: JSONObject.NULL)
    }

    private fun fail(message: String) = synchronized(lock) {
        state = "failed"
        error = message
    }

    /** From MainActivity.onActivityResult. */
    fun onResult(activity: Activity, resultCode: Int, data: Intent?) {
        if (resultCode != Activity.RESULT_OK || data == null) {
            synchronized(lock) { state = "cancelled" }
            return
        }
        val uris = mutableListOf<Uri>()
        data.clipData?.let { clip -> for (i in 0 until clip.itemCount) uris.add(clip.getItemAt(i).uri) }
        if (uris.isEmpty()) data.data?.let { uris.add(it) }
        val target = synchronized(lock) {
            state = "reading"
            dir
        } ?: return fail("no folder for pictures")
        val resolver = activity.applicationContext.contentResolver
        Thread {
            val saved = JSONArray()
            val problems = mutableListOf<String>()
            target.mkdirs()
            val stamp = System.currentTimeMillis()
            for ((i, uri) in uris.withIndex()) {
                try {
                    val file = File(target, "picked-$stamp-$i.img")
                    save(ImageDecoder.createSource(resolver, uri), file)
                    saved.put(file.path)
                } catch (t: Throwable) {
                    problems.add("picture ${i + 1}: ${t.message ?: t.javaClass.simpleName}")
                }
            }
            synchronized(lock) {
                files = saved
                state = if (saved.length() > 0) "done" else "failed"
                error = if (problems.isEmpty()) null else "Some pictures could not be read (${problems.joinToString("; ")})"
            }
        }.start()
    }

    /** Decodes upright, scales to cover 1280×720 and writes SFIM. */
    private fun save(source: ImageDecoder.Source, file: File) {
        val bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            // Decode no bigger than needed (saves memory on big photos).
            val w = info.size.width
            val h = info.size.height
            var sample = 1
            while (w / (sample * 2) >= FRAME_W && h / (sample * 2) >= FRAME_H) sample *= 2
            decoder.setTargetSampleSize(sample)
        }
        try {
            val scale = maxOf(FRAME_W.toFloat() / bitmap.width, FRAME_H.toFloat() / bitmap.height).coerceAtMost(1f)
            val w = maxOf(1, (bitmap.width * scale).toInt())
            val h = maxOf(1, (bitmap.height * scale).toInt())
            val out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
            Canvas(out).drawBitmap(
                bitmap, null, Rect(0, 0, w, h),
                Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG),
            )
            writeSfim(out, file)
            writeFaces(out, file)
            out.recycle()
        } finally {
            bitmap.recycle()
        }
    }

    /**
     * The test pictures shipped in the test build (src/debug/assets/testpics/
     * photo-test-N.jpg), written once as SFIM into `dir`. Returns their paths,
     * in order; none in a release build, which then uses drawn pictures.
     */
    fun testPictures(app: StoryFilmApp, args: JSONObject): JSONArray {
        val dir = File(args.getString("dir"))
        dir.mkdirs()
        val names = app.assets.list("testpics").orEmpty().filter { it.endsWith(".jpg") }.sorted()
        val out = JSONArray()
        for (name in names) {
            val file = File(dir, name.removeSuffix(".jpg") + ".img")
            if (!file.isFile || !facesFile(file).isFile) {
                val bitmap = app.assets.open("testpics/$name").use { BitmapFactory.decodeStream(it) }
                    ?: throw IllegalStateException("could not read the test picture $name")
                try {
                    writeSfim(bitmap, file)
                    writeFaces(bitmap, file)
                } finally {
                    bitmap.recycle()
                }
            }
            out.put(file.path)
        }
        return out
    }

    private const val MAX_FACES = 8
    private val FACE_SIDES = intArrayOf(640, 400, 256)

    /** `picked-1-0.img` → `picked-1-0.faces.json` (read by Rust: film/job.rs). */
    fun facesFile(picture: File): File = File(picture.path.removeSuffix(".img") + ".faces.json")

    /**
     * Finds faces with Android's own detector (android.media.FaceDetector:
     * part of every phone, no download, faces looking roughly at the
     * camera) and writes them next to the picture, 0 to 1 of its width and
     * height, so the film keeps them in view (D30). Never fails the
     * picture: if it finds nothing or goes wrong, the film aims as before.
     * Returns the number of faces, or -1 on an error.
     */
    fun writeFaces(bitmap: Bitmap, picture: File): Int {
        var faces = JSONArray()
        var best = -1f
        val tried = JSONArray()
        var error: String? = null
        // The detector finds faces of some sizes better than others: try a
        // few picture sizes and keep the one with the surest face.
        for (side in FACE_SIDES) {
            try {
                val found = findFaces(bitmap, side)
                var sure = 0f
                for (i in 0 until found.length()) sure = maxOf(sure, found.getJSONArray(i).getDouble(4).toFloat())
                tried.put(JSONObject().put("side", side).put("found", found.length()).put("best", sure.toDouble()))
                if (found.length() > 0 && sure > best) {
                    best = sure
                    faces = found
                }
            } catch (t: Throwable) {
                error = t.message ?: t.javaClass.simpleName
                tried.put(JSONObject().put("side", side).put("error", error))
            }
        }
        try {
            val json = JSONObject()
                .put("faces", faces)
                .put("detector", "android.media.FaceDetector")
                .put("tried", tried)
                .put("error", error ?: JSONObject.NULL)
            facesFile(picture).writeText(json.toString())
        } catch (_: Throwable) {
            return -1
        }
        return faces.length()
    }

    /**
     * Every face the detector reports at `side` pixels (longest side), as
     * [left, top, right, bottom, confidence], 0 to 1 of the picture. Rust
     * decides which are sure enough (film/job.rs).
     */
    private fun findFaces(bitmap: Bitmap, side: Int): JSONArray {
        // Small and RGB 565 with an even width, as the detector needs.
        val scale = minOf(1f, side.toFloat() / maxOf(bitmap.width, bitmap.height))
        val w = maxOf(2, (bitmap.width * scale).toInt()) and 1.inv()
        val h = maxOf(2, (bitmap.height * scale).toInt())
        val small = Bitmap.createBitmap(w, h, Bitmap.Config.RGB_565)
        Canvas(small).drawBitmap(bitmap, null, Rect(0, 0, w, h), Paint(Paint.FILTER_BITMAP_FLAG))
        val found = arrayOfNulls<FaceDetector.Face>(MAX_FACES)
        val n = try {
            FaceDetector(w, h, MAX_FACES).findFaces(small, found)
        } finally {
            small.recycle()
        }
        val out = JSONArray()
        val mid = PointF()
        for (i in 0 until n) {
            val face = found[i] ?: continue
            face.getMidPoint(mid)
            // From the eyes to the face: about one eye distance to each
            // side and up to the forehead, nearly two down to the chin.
            val e = face.eyesDistance()
            out.put(
                JSONArray()
                    .put(((mid.x - 1.1f * e) / w).toDouble())
                    .put(((mid.y - 1.1f * e) / h).toDouble())
                    .put(((mid.x + 1.1f * e) / w).toDouble())
                    .put(((mid.y + 1.8f * e) / h).toDouble())
                    .put(face.confidence().toDouble()),
            )
        }
        return out
    }

    /** "SFIM", width and height (little-endian), then RGB bytes. */
    fun writeSfim(bitmap: Bitmap, file: File) {
        val w = bitmap.width
        val h = bitmap.height
        val row = IntArray(w)
        val tmp = File(file.path + ".part")
        FileOutputStream(tmp).use { stream ->
            val header = ByteBuffer.allocate(12).order(ByteOrder.LITTLE_ENDIAN)
            header.put("SFIM".toByteArray()).putInt(w).putInt(h)
            stream.write(header.array())
            val rgb = ByteArray(w * 3)
            for (y in 0 until h) {
                bitmap.getPixels(row, 0, w, 0, y, w, 1)
                for (x in 0 until w) {
                    val c = row[x]
                    rgb[x * 3] = (c shr 16).toByte()
                    rgb[x * 3 + 1] = (c shr 8).toByte()
                    rgb[x * 3 + 2] = c.toByte()
                }
                stream.write(rgb)
            }
            stream.fd.sync()
        }
        if (!tmp.renameTo(file)) throw IllegalStateException("could not save the picture")
    }
}
