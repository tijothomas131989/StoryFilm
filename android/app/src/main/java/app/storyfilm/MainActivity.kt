package app.storyfilm

import android.app.NativeActivity

/**
 * The whole app runs in Rust (libstoryfilm.so). This class only exists so
 * that Android-only services (text-to-speech, the video encoder, files)
 * can be added here later, in Kotlin, behind the Rust ports.
 */
class MainActivity : NativeActivity()
