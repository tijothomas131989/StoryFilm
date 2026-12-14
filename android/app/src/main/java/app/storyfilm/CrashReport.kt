package app.storyfilm

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import java.io.File
import java.io.PrintWriter
import java.io.StringWriter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Crash reports the owner can read and copy on the phone, without a
 * computer. Three sources:
 *  1. `crash-report.txt` in the app's files folder, written by the Rust
 *     panic hook or by the Java crash handler below.
 *  2. Android's record of why the app last died (Android 11 and newer),
 *     which also covers native crashes that leave no file.
 *  3. A native library that fails to load (checked in LaunchActivity).
 */
object CrashReport {
    /** Same name as in crates/app/src/lib.rs. */
    const val FILE_NAME = "crash-report.txt"
    private const val PREFS = "crash"
    private const val SEEN_EXIT = "seen_exit_time"

    fun file(context: Context) = File(context.filesDir, FILE_NAME)

    /** A short header that says which phone and which build. */
    fun deviceInfo(context: Context): String {
        val pkg = context.packageManager.getPackageInfo(context.packageName, 0)
        return buildString {
            appendLine("App: ${context.packageName} ${pkg.versionName}")
            appendLine("Phone: ${Build.MANUFACTURER} ${Build.MODEL} (${Build.DEVICE})")
            appendLine("Android: ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
            appendLine("ABIs: ${Build.SUPPORTED_ABIS.joinToString()}")
            appendLine("Time: ${now()}")
        }
    }

    fun now(): String = SimpleDateFormat("yyyy-MM-dd HH:mm:ss Z", Locale.US).format(Date())

    fun stackTrace(t: Throwable): String {
        val sw = StringWriter()
        t.printStackTrace(PrintWriter(sw))
        return sw.toString()
    }

    /** Saves a report so the next launch shows it. Never throws. */
    fun save(context: Context, title: String, details: String) {
        try {
            file(context).writeText("$title\n\n${deviceInfo(context)}\n$details\n")
        } catch (_: Throwable) {
        }
    }

    /**
     * The report waiting to be shown, if any: the saved file, plus
     * Android's record of a crash that happened after the last one shown.
     */
    fun pending(context: Context): String? {
        val parts = mutableListOf<String>()
        val f = file(context)
        if (f.exists()) {
            parts += try { f.readText() } catch (t: Throwable) { "Could not read $f: $t" }
        }
        lastCrashExit(context)?.let { parts += it }
        return if (parts.isEmpty()) null else parts.joinToString("\n\n----\n\n")
    }

    /** Clears the report after the owner has seen it. */
    fun clear(context: Context) {
        file(context).delete()
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putLong(SEEN_EXIT, System.currentTimeMillis()).apply()
    }

    private fun lastCrashExit(context: Context): String? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
        return try {
            val seen = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getLong(SEEN_EXIT, 0)
            val am = context.getSystemService(ActivityManager::class.java)
            val exit = am.getHistoricalProcessExitReasons(context.packageName, 0, 5)
                .firstOrNull { it.timestamp > seen && isCrash(it.reason) } ?: return null
            buildString {
                appendLine("Android says the app stopped: ${reasonName(exit.reason)}")
                appendLine("When: ${SimpleDateFormat("yyyy-MM-dd HH:mm:ss Z", Locale.US).format(Date(exit.timestamp))}")
                appendLine("Process: ${exit.processName}  status: ${exit.status}")
                exit.description?.let { appendLine("Details: $it") }
                if (exit.reason == ApplicationExitInfo.REASON_CRASH) {
                    exit.traceInputStream?.bufferedReader()?.use { appendLine(it.readText().take(20_000)) }
                }
            }
        } catch (t: Throwable) {
            "Could not read Android's exit record: $t"
        }
    }

    private fun isCrash(reason: Int) = reason == ApplicationExitInfo.REASON_CRASH ||
        reason == ApplicationExitInfo.REASON_CRASH_NATIVE ||
        reason == ApplicationExitInfo.REASON_ANR ||
        reason == ApplicationExitInfo.REASON_INITIALIZATION_FAILURE

    private fun reasonName(reason: Int) = when (reason) {
        ApplicationExitInfo.REASON_CRASH -> "Java/Kotlin crash"
        ApplicationExitInfo.REASON_CRASH_NATIVE -> "native crash (Rust or C++)"
        ApplicationExitInfo.REASON_ANR -> "not responding (ANR)"
        ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "failed to start"
        else -> "reason $reason"
    }
}
