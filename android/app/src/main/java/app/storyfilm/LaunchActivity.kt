package app.storyfilm

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/**
 * First screen. Before opening the Rust app it checks:
 *  - is there a crash report from last time? Then show it.
 *  - does the native library load? If not, show why.
 * Only then does it open MainActivity (the Rust app).
 */
class LaunchActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val pending = CrashReport.pending(this)
        if (pending != null) {
            showCrash(pending)
            return
        }

        try {
            System.loadLibrary("storyfilm")
        } catch (t: Throwable) {
            val report = "The app's native library (libstoryfilm.so) could not be loaded.\n\n" +
                CrashReport.deviceInfo(this) + "\n" + CrashReport.stackTrace(t)
            CrashReport.save(this, "StoryFilm could not start", CrashReport.stackTrace(t))
            showCrash(report)
            return
        }

        startActivity(Intent(this, MainActivity::class.java))
        finish()
    }

    private fun showCrash(report: String) {
        startActivity(Intent(this, CrashActivity::class.java).putExtra(CrashActivity.EXTRA_REPORT, report))
        finish()
    }
}
