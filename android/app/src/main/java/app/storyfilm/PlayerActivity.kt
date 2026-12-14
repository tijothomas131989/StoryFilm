package app.storyfilm

import android.app.Activity
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.MediaController
import android.widget.VideoView
import java.io.File

/**
 * Plays a finished film inside the app, with Android's own play, pause
 * and seek controls. Opened with the film's file path.
 */
class PlayerActivity : Activity() {
    private lateinit var video: VideoView

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val path = intent.getStringExtra(EXTRA_PATH)
        if (path == null || !File(path).isFile) {
            finish()
            return
        }
        val frame = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        video = VideoView(this)
        frame.addView(
            video,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.CENTER,
            ),
        )
        setContentView(frame)
        val controls = MediaController(this)
        controls.setAnchorView(video)
        video.setMediaController(controls)
        video.setVideoURI(Uri.fromFile(File(path)))
        video.setOnPreparedListener {
            video.seekTo(state?.getInt("at") ?: 0)
            video.start()
            controls.show(2500)
        }
        video.setOnCompletionListener { controls.show(0) }
        video.setOnErrorListener { _, what, extra ->
            android.widget.Toast.makeText(this, "This film could not be played ($what, $extra).", android.widget.Toast.LENGTH_LONG).show()
            true
        }
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        if (this::video.isInitialized) out.putInt("at", video.currentPosition)
    }

    companion object {
        const val EXTRA_PATH = "path"
    }
}
