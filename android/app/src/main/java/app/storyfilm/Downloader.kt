package app.storyfilm

import android.content.Context
import android.os.StatFs
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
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
        val dest = File(args.getString("dest"))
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

    private fun run(context: Context, job: Job, url: URL, dest: File, bytes: Long, sha: String) {
        dest.parentFile?.mkdirs()
        if (dest.exists() && dest.length() == bytes) {
            job.done = bytes
            job.state = "done"
            return
        }
        val part = File(dest.path + ".part")
        if (part.length() > bytes) part.delete()
        val free = StatFs(dest.parentFile!!.path).availableBytes
        val need = bytes - part.length()
        if (free < need + 200L * 1024 * 1024) {
            throw IOException("Not enough free space: this file needs ${mb(need)} MB more, the phone has ${mb(free)} MB free.")
        }

        val digest = MessageDigest.getInstance("SHA-256")
        if (part.length() > 0) {
            job.state = "checking"
            hashInto(digest, part, job)
        }
        job.done = part.length()
        job.state = "downloading"

        var failures = 0
        while (job.done < bytes) {
            if (job.cancel) throw IOException("Stopped.")
            try {
                fetch(job, url, part, digest, bytes)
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
            part.delete()
            throw IOException("The downloaded file is damaged (wrong checksum). It was deleted; please try again.")
        }
        if (!part.renameTo(dest)) throw IOException("Could not save the file.")
        job.state = "done"
    }

    /** One request: follows allowed redirects and appends to [part]. */
    private fun fetch(job: Job, start: URL, part: File, digest: MessageDigest, bytes: Long) {
        var url = start
        repeat(10) {
            val have = part.length()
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
                            digest.reset()
                            job.done = 0
                        }
                        conn.inputStream.use { input ->
                            FileOutputStream(part, append).use { out ->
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
                        part.delete(); digest.reset(); job.done = 0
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

    private fun hashInto(digest: MessageDigest, file: File, job: Job) {
        FileInputStream(file).use { input ->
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
    }

    private fun simpleWords(e: IOException): String = when (e) {
        is UnknownHostException -> "No internet connection."
        is java.net.SocketTimeoutException -> "The internet connection is too slow or stopped."
        else -> e.message ?: "The download failed."
    }

    private fun mb(b: Long) = b / (1024 * 1024)
}
