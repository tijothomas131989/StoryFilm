package app.storyfilm

import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.StatFs
import android.provider.DocumentsContract
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.UnknownHostException
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import kotlin.concurrent.thread

/**
 * Downloads model files. The only network code in StoryFilm.
 *
 * - Only https, and only Hugging Face hosts ([ALLOWED_DOMAINS], the same
 *   list as Rust's `DOWNLOAD_DOMAINS`). Every redirect is checked.
 * - Nothing is ever sent: plain GET requests, no story text, no ids.
 * - Resumes a half-done file (`.part`) with a Range request.
 * - Checks the SHA-256 before the file gets its real name, so a file
 *   with its real name is always complete and correct.
 */
object Downloader {
    val ALLOWED_DOMAINS = listOf("huggingface.co", "hf.co")

    fun isAllowedHost(host: String?): Boolean {
        val h = host?.lowercase() ?: return false
        return ALLOWED_DOMAINS.any { d ->
            h == d || (h.endsWith(".$d") && h.removeSuffix(".$d").split('.').all { label ->
                label.isNotEmpty() && label.all { it.isLetterOrDigit() && it.code < 128 || it == '-' }
            })
        }
    }

    private class Job(val id: String) {
        @Volatile var state = "starting" // starting, checking, downloading, verifying, done, failed, cancelled
        @Volatile var done = 0L
        @Volatile var total = 0L
        @Volatile var error: String? = null
        @Volatile var cancel = false
    }

    private val jobs = ConcurrentHashMap<String, Job>()

    fun start(context: Context, args: JSONObject): JSONObject {
        val id = args.getString("id")
        val running = jobs[id]
        if (running != null && running.state !in listOf("done", "failed", "cancelled")) return describe(running)
        val url = args.getString("url")
        val dest: Target = if (args.has("tree")) {
            DocTarget(context, Uri.parse(args.getString("tree")), args.getString("name"))
        } else {
            FileTarget(File(args.getString("dest")))
        }
        val bytes = args.getLong("bytes")
        val sha = args.getString("sha256").lowercase()
        val first = URL(url)
        require(first.protocol == "https" && isAllowedHost(first.host)) { "This download address is not allowed: ${first.host}" }
        val job = Job(id).also { it.total = bytes }
        jobs[id] = job
        thread(name = "download-$id", isDaemon = true) {
            try {
                run(context, job, first, dest, bytes, sha)
            } catch (t: Throwable) {
                job.error = t.message ?: t.javaClass.simpleName
                job.state = if (job.cancel) "cancelled" else "failed"
            }
        }
        return describe(job)
    }

    fun status(id: String): JSONObject = describe(jobs[id] ?: Job(id).also { it.state = "none" })

    fun cancel(id: String): JSONObject {
        jobs[id]?.cancel = true
        return status(id)
    }

    private fun describe(job: Job): JSONObject = JSONObject()
        .put("id", job.id)
        .put("state", job.state)
        .put("done", job.done)
        .put("total", job.total)
        .put("error", job.error ?: JSONObject.NULL)

    /**
     * Where a download goes: a file in the app's storage, or a file in the
     * folder the person picked (see [ModelFolder]). The half-done file is
     * "<name>.part"; it gets its real name only after the checksum matched.
     */
    private interface Target {
        /** Size of a finished file with the real name, or -1. */
        fun finishedSize(): Long
        fun partSize(): Long
        fun deletePart()
        fun readPart(): InputStream
        fun appendPart(): OutputStream
        fun finish()
        fun freeBytes(context: Context): Long = StatFs(context.filesDir.path).availableBytes
    }

    private class FileTarget(val dest: File) : Target {
        val part = File(dest.path + ".part")
        init { dest.parentFile?.mkdirs() }
        override fun finishedSize() = if (dest.exists()) dest.length() else -1L
        override fun partSize() = part.length()
        override fun deletePart() { part.delete() }
        override fun readPart(): InputStream = FileInputStream(part)
        override fun appendPart(): OutputStream = FileOutputStream(part, true)
        override fun finish() {
            if (!part.renameTo(dest)) throw IOException("Could not save the file.")
        }
        override fun freeBytes(context: Context): Long = StatFs(dest.parentFile!!.path).availableBytes
    }

    private class DocTarget(val context: Context, val tree: Uri, val name: String) : Target {
        val resolver = context.contentResolver
        val partName = "$name.part"
        fun find(n: String): JSONObject? {
            val files = ModelFolder.list(context, JSONObject().put("tree", tree.toString()))
            return (0 until files.length()).map { files.getJSONObject(it) }.firstOrNull { it.getString("name") == n }
        }
        fun partUri(): Uri = find(partName)?.let { Uri.parse(it.getString("uri")) }
            ?: Uri.parse(ModelFolder.create(context, JSONObject().put("tree", tree.toString()).put("name", partName)))
        override fun finishedSize() = find(name)?.getLong("size") ?: -1L
        override fun partSize() = find(partName)?.getLong("size") ?: 0L
        override fun deletePart() {
            find(partName)?.let { DocumentsContract.deleteDocument(resolver, Uri.parse(it.getString("uri"))) }
        }
        override fun readPart(): InputStream = resolver.openInputStream(partUri())
            ?: throw IOException("Could not read the half-done file.")
        override fun appendPart(): OutputStream {
            val pfd = resolver.openFileDescriptor(partUri(), "wa")
                ?: throw IOException("Could not write to the models folder.")
            return ParcelFileDescriptor.AutoCloseOutputStream(pfd)
        }
        override fun finish() {
            find(name)?.let { DocumentsContract.deleteDocument(resolver, Uri.parse(it.getString("uri"))) }
            val part = find(partName) ?: throw IOException("The downloaded file went missing.")
            ModelFolder.rename(context, JSONObject().put("uri", part.getString("uri")).put("name", name))
        }
    }

    private fun run(context: Context, job: Job, url: URL, dest: Target, bytes: Long, sha: String) {
        if (dest.finishedSize() == bytes) {
            job.done = bytes
            job.state = "done"
            return
        }
        if (dest.partSize() > bytes) dest.deletePart()
        val free = dest.freeBytes(context)
        val need = bytes - dest.partSize()
        if (free < need + 200L * 1024 * 1024) {
            throw IOException("Not enough free space: this file needs ${mb(need)} MB more, the phone has ${mb(free)} MB free.")
        }

        val digest = MessageDigest.getInstance("SHA-256")
        if (dest.partSize() > 0) {
            job.state = "checking"
            dest.readPart().use { hashInto(digest, it, job) }
        }
        job.done = dest.partSize()
        job.state = "downloading"

        var failures = 0
        while (job.done < bytes) {
            if (job.cancel) throw IOException("Stopped.")
            try {
                fetch(job, url, dest, digest, bytes)
                failures = 0
            } catch (e: IOException) {
                if (job.cancel) throw IOException("Stopped.")
                failures++
                if (failures > 5) throw IOException(simpleWords(e))
                Thread.sleep(2000L * failures)
            }
        }
        job.state = "verifying"
        val hex = digest.digest().joinToString("") { "%02x".format(it) }
        if (hex != sha) {
            dest.deletePart()
            throw IOException("The downloaded file is damaged (wrong checksum). It was deleted; please try again.")
        }
        dest.finish()
        job.state = "done"
    }

    /** One request: follows allowed redirects and appends to the half-done file. */
    private fun fetch(job: Job, start: URL, dest: Target, digest: MessageDigest, bytes: Long) {
        var url = start
        repeat(10) {
            val have = dest.partSize()
            val conn = url.openConnection() as HttpURLConnection
            conn.instanceFollowRedirects = false
            conn.connectTimeout = 20_000
            conn.readTimeout = 60_000
            conn.setRequestProperty("User-Agent", "StoryFilm")
            if (have > 0) conn.setRequestProperty("Range", "bytes=$have-")
            try {
                val code = conn.responseCode
                when (code) {
                    301, 302, 303, 307, 308 -> {
                        val next = URL(url, conn.getHeaderField("Location") ?: throw IOException("Bad redirect."))
                        if (next.protocol != "https" || !isAllowedHost(next.host)) {
                            throw SecurityException("The download tried to go to a host that is not allowed: ${next.host}")
                        }
                        url = next
                        return@repeat
                    }
                    200, 206 -> {
                        val append = code == 206 && have > 0
                        if (!append && have > 0) {
                            // The server ignored the range: start again.
                            dest.deletePart()
                            digest.reset()
                            job.done = 0
                        }
                        conn.inputStream.use { input ->
                            dest.appendPart().use { out ->
                                val buf = ByteArray(1 shl 20)
                                while (true) {
                                    if (job.cancel) throw IOException("Stopped.")
                                    val n = input.read(buf)
                                    if (n < 0) break
                                    out.write(buf, 0, n)
                                    digest.update(buf, 0, n)
                                    job.done += n
                                    if (job.done > bytes) throw IOException("The file is bigger than expected.")
                                }
                            }
                        }
                        return
                    }
                    416 -> if (have == bytes) return else {
                        dest.deletePart(); digest.reset(); job.done = 0
                        throw IOException("Download had to restart.")
                    }
                    401, 403 -> throw SecurityException("The server refused the download (HTTP $code).")
                    404 -> throw SecurityException("The file is no longer on the server (HTTP 404).")
                    else -> throw IOException("The server answered HTTP $code.")
                }
            } finally {
                conn.disconnect()
            }
        }
        throw IOException("Too many redirects.")
    }

    private fun hashInto(digest: MessageDigest, input: InputStream, job: Job) {
        val buf = ByteArray(1 shl 20)
        var seen = 0L
        while (true) {
            if (job.cancel) throw IOException("Stopped.")
            val n = input.read(buf)
            if (n < 0) break
            digest.update(buf, 0, n)
            seen += n
            job.done = seen
        }
    }

    private fun simpleWords(e: IOException): String = when (e) {
        is UnknownHostException -> "No internet connection."
        is java.net.SocketTimeoutException -> "The internet connection is too slow or stopped."
        else -> e.message ?: "The download failed."
    }

    private fun mb(b: Long) = b / (1024 * 1024)
}
