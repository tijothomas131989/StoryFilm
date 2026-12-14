package app.storyfilm

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast

/**
 * Shows why the app crashed, with Copy, so the owner can paste it into a
 * chat without a computer. Plain Android views: works even when the Rust
 * library cannot load.
 */
class CrashActivity : Activity() {
    companion object {
        /** Report text to show; if missing, the saved report is read. */
        const val EXTRA_REPORT = "report"
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val report = intent.getStringExtra(EXTRA_REPORT)
            ?: CrashReport.pending(this)
            ?: "No crash report was found."
        val pad = (16 * resources.displayMetrics.density).toInt()

        val title = TextView(this).apply {
            text = "StoryFilm stopped"
            textSize = 22f
            setTextColor(Color.rgb(255, 210, 74))
            setTypeface(typeface, Typeface.BOLD)
        }
        val hint = TextView(this).apply {
            text = "Tap Copy and paste this into your chat with Claude."
            textSize = 14f
            setTextColor(Color.rgb(184, 192, 224))
            setPadding(0, pad / 2, 0, pad / 2)
        }
        val body = TextView(this).apply {
            text = report
            textSize = 12f
            typeface = Typeface.MONOSPACE
            setTextColor(Color.WHITE)
            setTextIsSelectable(true)
        }
        val copy = Button(this).apply {
            text = "Copy"
            setOnClickListener {
                val cm = getSystemService(ClipboardManager::class.java)
                cm.setPrimaryClip(ClipData.newPlainText("StoryFilm crash report", report))
                Toast.makeText(this@CrashActivity, "Copied", Toast.LENGTH_SHORT).show()
            }
        }
        val again = Button(this).apply {
            text = "Open app again"
            setOnClickListener {
                CrashReport.clear(this@CrashActivity)
                startActivity(
                    Intent(this@CrashActivity, LaunchActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
                )
                finish()
            }
        }
        val buttons = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            addView(copy)
            addView(again)
        }
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad * 2, pad, pad)
            addView(title)
            addView(hint)
            addView(buttons)
            addView(body)
        }
        setContentView(
            ScrollView(this).apply {
                setBackgroundColor(Color.rgb(13, 20, 48))
                addView(column, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
            },
        )
    }
}
