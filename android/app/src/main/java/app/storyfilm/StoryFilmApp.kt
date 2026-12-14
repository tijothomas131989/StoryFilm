package app.storyfilm

import android.app.Application
import android.content.Intent
import kotlin.system.exitProcess

/**
 * Catches Java/Kotlin crashes in any thread, saves the reason, and opens
 * the crash screen (in its own process, so it survives this one dying).
 */
class StoryFilmApp : Application() {
    override fun onCreate() {
        super.onCreate()
        if (isCrashProcess()) return
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            try {
                CrashReport.save(
                    this,
                    "StoryFilm crashed (Java/Kotlin, thread \"${thread.name}\")",
                    CrashReport.stackTrace(error),
                )
                startActivity(
                    Intent(this, CrashActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
                )
            } catch (_: Throwable) {
            }
            if (previous != null) previous.uncaughtException(thread, error) else exitProcess(10)
        }
    }

    private fun isCrashProcess(): Boolean =
        if (android.os.Build.VERSION.SDK_INT >= 28) Application.getProcessName().endsWith(":crash") else false
}
