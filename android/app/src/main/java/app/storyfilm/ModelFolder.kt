package app.storyfilm

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * The "StoryFilm Models" folder and model files the person picks, through
 * Android's file picker (no storage permission).
 *
 * - Files in a folder the person picked stay when the app is uninstalled.
 *   After a reinstall the person picks the folder again.
 * - Android keeps the permission across restarts (persistable permission).
 * - Rust reads and writes the files through file descriptors from
 *   [open]: the engines read them in place, no second copy.
 */
object ModelFolder {
    const val FOLDER_REQUEST = 4104
    const val FILES_REQUEST = 4105
    const val FOLDER_NAME = "StoryFilm Models"
    private const val STORAGE = "com.android.externalstorage.documents"

    private val lock = Any()
    private var folderState = "idle"
    private var folderResult = JSONObject()
    private var filesState = "idle"
    private var filesResult = JSONArray()

    // ---- picking ----

    /** Opens the folder picker, starting in "StoryFilm Models" if it exists. */
    fun pickFolder(app: StoryFilmApp): Boolean {
        val activity = app.currentActivity() ?: throw IllegalStateException("open StoryFilm first")
        // Make the folder if Android lets the app (it often does), so the
        // picker can open in it. If not, the person makes it in the picker.
        val made = runCatching {
            @Suppress("DEPRECATION")
            File(Environment.getExternalStorageDirectory(), FOLDER_NAME).let { it.isDirectory || it.mkdirs() }
        }.getOrDefault(false)
        android.util.Log.i("StoryFilm", "model folder: \"$FOLDER_NAME\" ready before the picker: $made")
        synchronized(lock) {
            folderState = "picking"
            folderResult = JSONObject()
        }
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            putExtra(DocumentsContract.EXTRA_INITIAL_URI, DocumentsContract.buildDocumentUri(STORAGE, "primary:$FOLDER_NAME"))
            addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or Intent.FLAG_GRANT_PREFIX_URI_PERMISSION,
            )
        }
        activity.runOnUiThread {
            try {
                activity.startActivityForResult(intent, FOLDER_REQUEST)
            } catch (t: Throwable) {
                synchronized(lock) {
                    folderState = "failed"
                    folderResult = JSONObject().put("error", "The folder picker did not open: ${t.message}")
                }
            }
        }
        return true
    }

    /** {"state": idle|picking|done|cancelled|failed, "tree", "name", "error"} */
    fun folderStatus(): JSONObject = synchronized(lock) { JSONObject(folderResult.toString()).put("state", folderState) }

    fun onFolderResult(activity: Activity, resultCode: Int, data: Intent?) {
        val tree = data?.data
        if (resultCode != Activity.RESULT_OK || tree == null) {
            synchronized(lock) { folderState = "cancelled" }
            return
        }
        try {
            activity.contentResolver.takePersistableUriPermission(
                tree,
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
            val name = displayName(activity, rootOf(tree)) ?: tree.lastPathSegment ?: "folder"
            synchronized(lock) {
                folderState = "done"
                folderResult = JSONObject().put("tree", tree.toString()).put("name", name)
            }
        } catch (t: Throwable) {
            synchronized(lock) {
                folderState = "failed"
                folderResult = JSONObject().put("error", "Android did not give access to the folder: ${t.message}")
            }
        }
    }

    /** Opens the file picker for model files anywhere on the phone. */
    fun pickFiles(app: StoryFilmApp): Boolean {
        val activity = app.currentActivity() ?: throw IllegalStateException("open StoryFilm first")
        synchronized(lock) {
            filesState = "picking"
            filesResult = JSONArray()
        }
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            type = "*/*"
            addCategory(Intent.CATEGORY_OPENABLE)
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        }
        activity.runOnUiThread {
            try {
                activity.startActivityForResult(intent, FILES_REQUEST)
            } catch (t: Throwable) {
                synchronized(lock) { filesState = "failed" }
            }
        }
        return true
    }

    /** {"state", "files": [{"uri", "name", "size", "modified"}]} */
    fun filesStatus(): JSONObject = synchronized(lock) {
        JSONObject().put("state", filesState).put("files", JSONArray(filesResult.toString()))
    }

    fun onFilesResult(activity: Activity, resultCode: Int, data: Intent?) {
        if (resultCode != Activity.RESULT_OK || data == null) {
            synchronized(lock) { filesState = "cancelled" }
            return
        }
        val uris = mutableListOf<Uri>()
        data.clipData?.let { clip -> for (i in 0 until clip.itemCount) uris.add(clip.getItemAt(i).uri) }
        if (uris.isEmpty()) data.data?.let { uris.add(it) }
        val out = JSONArray()
        for (uri in uris) {
            runCatching {
                activity.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            runCatching { out.put(info(activity, uri)) }
        }
        synchronized(lock) {
            filesResult = out
            filesState = "done"
        }
    }

    // ---- files ----

    private fun rootOf(tree: Uri): Uri =
        DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))

    private fun displayName(context: Context, uri: Uri): String? =
        context.contentResolver.query(uri, arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }

    /** {"tree"}: is the folder still there and may the app use it? */
    fun check(context: Context, args: JSONObject): JSONObject {
        val tree = Uri.parse(args.getString("tree"))
        val granted = context.contentResolver.persistedUriPermissions.any {
            it.uri == tree && it.isReadPermission && it.isWritePermission
        }
        val name = if (granted) runCatching { displayName(context, rootOf(tree)) }.getOrNull() else null
        return JSONObject().put("access", granted && name != null).put("name", name ?: JSONObject.NULL)
    }

    /** {"tree"}: the files in the folder (not in folders inside it). */
    fun list(context: Context, args: JSONObject): JSONArray {
        val tree = Uri.parse(args.getString("tree"))
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        val cols = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_SIZE,
            Document.COLUMN_LAST_MODIFIED, Document.COLUMN_MIME_TYPE,
        )
        val out = JSONArray()
        val cursor = context.contentResolver.query(children, cols, null, null, null)
            ?: throw IllegalStateException("The folder could not be read. Pick it again.")
        cursor.use { c ->
            while (c.moveToNext()) {
                if (c.getString(4) == Document.MIME_TYPE_DIR) continue
                out.put(
                    JSONObject()
                        .put("uri", DocumentsContract.buildDocumentUriUsingTree(tree, c.getString(0)).toString())
                        .put("name", c.getString(1))
                        .put("size", if (c.isNull(2)) 0L else c.getLong(2))
                        .put("modified", if (c.isNull(3)) 0L else c.getLong(3)),
                )
            }
        }
        return out
    }

    /** {"uri"}: name, size and time of one file. */
    fun info(context: Context, uri: Uri): JSONObject {
        val cols = arrayOf(Document.COLUMN_DISPLAY_NAME, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED)
        context.contentResolver.query(uri, cols, null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                return JSONObject()
                    .put("uri", uri.toString())
                    .put("name", c.getString(0) ?: "")
                    .put("size", if (c.isNull(1)) 0L else c.getLong(1))
                    .put("modified", runCatching { if (c.isNull(2)) 0L else c.getLong(2) }.getOrDefault(0L))
            }
        }
        throw IllegalStateException("The file is no longer there.")
    }

    /**
     * {"uri", "mode": "r"|"rw"|"wt"}: an open file descriptor. Rust owns it
     * and closes it.
     */
    fun open(context: Context, args: JSONObject): Int {
        val uri = Uri.parse(args.getString("uri"))
        val mode = args.optString("mode", "r")
        require(mode in listOf("r", "rw", "wt")) { "bad mode $mode" }
        val pfd = context.contentResolver.openFileDescriptor(uri, mode)
            ?: throw IllegalStateException("Android could not open the file.")
        return pfd.detachFd()
    }

    /** {"tree", "name"}: makes an empty file in the folder; returns its uri. */
    fun create(context: Context, args: JSONObject): String {
        val tree = Uri.parse(args.getString("tree"))
        val name = args.getString("name")
        val uri = DocumentsContract.createDocument(context.contentResolver, rootOf(tree), "application/octet-stream", name)
            ?: throw IllegalStateException("Could not make $name in the folder.")
        val made = displayName(context, uri)
        if (made != name) {
            DocumentsContract.deleteDocument(context.contentResolver, uri)
            throw IllegalStateException("Android named the file \"$made\" instead of \"$name\".")
        }
        return uri.toString()
    }

    /** {"uri", "name"}: renames; returns the new uri. */
    fun rename(context: Context, args: JSONObject): String {
        val uri = Uri.parse(args.getString("uri"))
        val name = args.getString("name")
        val renamed = DocumentsContract.renameDocument(context.contentResolver, uri, name) ?: uri
        val got = displayName(context, renamed)
        if (got != name) throw IllegalStateException("Android named the file \"$got\" instead of \"$name\".")
        return renamed.toString()
    }

    /** {"uri"}: deletes the file. */
    fun delete(context: Context, args: JSONObject): Boolean =
        DocumentsContract.deleteDocument(context.contentResolver, Uri.parse(args.getString("uri")))

    /** {"uri"}: the app stops using a file picked with "Use from phone". */
    fun release(context: Context, args: JSONObject): Boolean {
        runCatching {
            context.contentResolver.releasePersistableUriPermission(
                Uri.parse(args.getString("uri")),
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        }
        return true
    }
}
