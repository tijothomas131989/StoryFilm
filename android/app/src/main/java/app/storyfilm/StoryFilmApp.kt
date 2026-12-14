package app.storyfilm

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.os.Bundle
import java.lang.ref.WeakReference
import kotlin.system.exitProcess

/**
 * Catches Java/Kotlin crashes in any thread, saves the reason, and opens
 * the crash screen (in its own process, so it survives this one dying).
 */
class StoryFilmApp : Application() {
    @Volatile private var current = WeakReference<Activity>(null)

    /** Set by Rust while a test runs (see Bridge.keepScreenOn). */
    @Volatile var keepScreenOn = false

    fun currentActivity(): Activity? = current.get()

    /** Called from Rust (see crates/app/src/platform). Returns JSON. */
    @Suppress("unused")
    fun bridge(command: String, json: String): String = Bridge.call(this, command, json)

    /**
     * One video frame from Rust (RGB bytes, read in place, not copied).
     * Kept apart from [bridge] because it runs 30 times a second.
     */
    @Suppress("unused")
    fun encodeFrame(handle: Int, rgb: java.nio.ByteBuffer, ptsUs: Long): String? =
        FilmEncoder.frame(handle, rgb, ptsUs)

    override fun onCreate() {
        super.onCreate()
        if (isCrashProcess()) return
        registerActivityLifecycleCallbacks(object : ActivityLifecycleCallbacks {
            override fun onActivityResumed(activity: Activity) {
                current = WeakReference(activity)
                if (keepScreenOn) Bridge.applyKeepScreenOn(activity, true)
            }
            override fun onActivityCreated(activity: Activity, state: Bundle?) {}
            override fun onActivityStarted(activity: Activity) {}
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivityStopped(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
            override fun onActivityDestroyed(activity: Activity) {
                if (current.get() === activity) current = WeakReference(null)
            }
        })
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
