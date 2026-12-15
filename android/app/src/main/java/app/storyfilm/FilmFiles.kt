package app.storyfilm

import android.app.Activity
import android.content.ClipData
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.provider.OpenableColumns
import org.json.JSONObject
import java.io.File

/**
 * Play, Share and Save for a finished film. StoryFilm itself never sends
 * anything: Share hands the film to the app the person picks, and Save
 * puts a copy in the phone's Movies folder.
 */
object FilmFiles {
    const val SAVE_REQUEST = 4102
    private const val AUTHORITY = "app.storyfilm.films"
    @Volatile private var pendingSave: File? = null
    @Volatile private var saveState = JSONObject().put("state", "idle")

    /** {"path"} */
    fun play(app: StoryFilmApp, args: JSONObject): Boolean {
        val file = existing(args)
        val context: Context = app.currentActivity() ?: app
        context.startActivity(
            Intent(context, PlayerActivity::class.java)
                .putExtra(PlayerActivity.EXTRA_PATH, file.path)
                .apply { if (context !is Activity) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) },
        )
        return true
    }

    /** {"path", "name"}: opens Android's share sheet. */
    fun share(app: StoryFilmApp, args: JSONObject): Boolean {
        val file = existing(args)
        val name = safeName(args.optString("name", "StoryFilm.mp4"))
        // Shared from a copy in the cache, under a friendly name.
        val dir = File(app.cacheDir, "share").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() }
        val copy = File(dir, name)
        file.copyTo(copy, overwrite = true)
        val uri = Uri.parse("content://$AUTHORITY/$name")
        val send = Intent(Intent.ACTION_SEND).apply {
            type = "video/mp4"
            putExtra(Intent.EXTRA_STREAM, uri)
            clipData = ClipData.newRawUri(name, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val chooser = Intent.createChooser(send, "Share film")
        val activity = app.currentActivity()
        if (activity != null) activity.startActivity(chooser)
        else app.startActivity(chooser.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        return true
    }

    /**
     * {"path", "name"}: copies the film to Movies/StoryFilm. On Android 9
     * the person picks the place (no storage permission needed).
     * → {"state": "saved", "where"} or {"state": "choosing"}.
     */
    fun save(app: StoryFilmApp, args: JSONObject): JSONObject {
        val file = existing(args)
        val name = safeName(args.optString("name", "StoryFilm.mp4"))
        if (Build.VERSION.SDK_INT >= 29) {
            val resolver = app.contentResolver
            val values = ContentValues().apply {
                put(MediaStore.Video.Media.DISPLAY_NAME, name)
                put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
                put(MediaStore.Video.Media.RELATIVE_PATH, Environment.DIRECTORY_MOVIES + "/StoryFilm")
                put(MediaStore.Video.Media.IS_PENDING, 1)
            }
            val uri = resolver.insert(MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), values)
                ?: throw IllegalStateException("the phone did not make room for the film")
            try {
                resolver.openOutputStream(uri)!!.use { out -> file.inputStream().use { it.copyTo(out) } }
                values.clear()
                values.put(MediaStore.Video.Media.IS_PENDING, 0)
                resolver.update(uri, values, null, null)
            } catch (t: Throwable) {
                resolver.delete(uri, null, null)
                throw t
            }
            saveState = JSONObject().put("state", "saved").put("where", "Movies/StoryFilm/$name")
            return saveState
        }
        val activity = app.currentActivity() ?: throw IllegalStateException("open StoryFilm first")
        pendingSave = file
        saveState = JSONObject().put("state", "choosing")
        activity.runOnUiThread {
            activity.startActivityForResult(
                Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = "video/mp4"
                    putExtra(Intent.EXTRA_TITLE, name)
                },
                SAVE_REQUEST,
            )
        }
        return saveState
    }

    fun saveStatus(): JSONObject = saveState

    /** From MainActivity.onActivityResult (Android 9 only). */
    fun onSaveResult(activity: Activity, resultCode: Int, data: Intent?) {
        val file = pendingSave
        val uri = data?.data
        if (resultCode != Activity.RESULT_OK || file == null || uri == null) {
            saveState = JSONObject().put("state", "cancelled")
            return
        }
        Thread {
            saveState = try {
                activity.contentResolver.openOutputStream(uri)!!.use { out -> file.inputStream().use { it.copyTo(out) } }
                JSONObject().put("state", "saved").put("where", "the place you picked")
            } catch (t: Throwable) {
                JSONObject().put("state", "failed").put("error", t.message ?: "copy failed")
            }
        }.start()
    }

    private fun existing(args: JSONObject): File {
        val file = File(args.getString("path"))
        if (!file.isFile) throw IllegalStateException("the film file is missing; make the film again")
        return file
    }

    private fun safeName(name: String): String {
        val clean = name.replace(Regex("[^A-Za-z0-9 ._-]"), "_").trim().ifEmpty { "StoryFilm.mp4" }
        return if (clean.endsWith(".mp4")) clean else "$clean.mp4"
    }

    /** Gives other apps read-only access to the film being shared. */
    class Provider : ContentProvider() {
        override fun onCreate(): Boolean = true

        private fun file(uri: Uri): File {
            val name = uri.lastPathSegment ?: throw SecurityException("no file")
            val dir = File(context!!.cacheDir, "share")
            val f = File(dir, name)
            if (f.parentFile?.canonicalPath != dir.canonicalPath || !f.isFile) throw SecurityException("not shared")
            return f
        }

        override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
            if (mode != "r") throw SecurityException("read only")
            return ParcelFileDescriptor.open(file(uri), ParcelFileDescriptor.MODE_READ_ONLY)
        }

        override fun getType(uri: Uri): String = "video/mp4"

        override fun query(uri: Uri, projection: Array<out String>?, selection: String?, args: Array<out String>?, sort: String?): Cursor {
            val f = file(uri)
            val cols: Array<String> =
                projection?.map { it }?.toTypedArray() ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
            val row = cols.map {
                when (it) {
                    OpenableColumns.DISPLAY_NAME -> f.name
                    OpenableColumns.SIZE -> f.length()
                    else -> null
                }
            }
            return MatrixCursor(cols).apply { addRow(row) }
        }

        override fun insert(uri: Uri, values: ContentValues?): Uri? = throw UnsupportedOperationException()
        override fun delete(uri: Uri, selection: String?, args: Array<out String>?): Int =
            throw UnsupportedOperationException()
        override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<out String>?): Int =
            throw UnsupportedOperationException()
    }
}
