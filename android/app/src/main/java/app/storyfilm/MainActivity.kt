package app.storyfilm

import android.app.NativeActivity
import android.content.Intent

/**
 * The whole app screen runs in Rust (libstoryfilm.so). This class only
 * receives answers from screens Android opens for us: the photo picker
 * and, on Android 9, "save as".
 */
class MainActivity : NativeActivity() {
    @Deprecated("NativeActivity has no newer result API")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
        when (requestCode) {
            Pictures.REQUEST -> Pictures.onResult(this, resultCode, data)
            FilmFiles.SAVE_REQUEST -> FilmFiles.onSaveResult(this, resultCode, data)
        }
    }
}
