package app.storyfilm

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.media.MediaMuxer
import android.opengl.EGL14
import android.opengl.EGLConfig
import android.opengl.EGLContext
import android.opengl.EGLDisplay
import android.opengl.EGLExt
import android.opengl.EGLSurface
import android.opengl.GLES20
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

/**
 * Turns Rust's RGB frames into H.264 video with the phone's own encoder.
 *
 * Each frame goes into a GL texture and is drawn onto the encoder's input
 * surface (the way Android's own tests feed an encoder: it works on every
 * phone, whatever colour layout the chip wants). One shot becomes one
 * small MP4; [join] puts the shots together without encoding them again.
 *
 * Everything for one clip runs on the thread that started it (GL needs
 * that). Errors are plain words for the film screen.
 */
object FilmEncoder {
    private const val MIME = MediaFormat.MIMETYPE_VIDEO_AVC
    private val clips = ConcurrentHashMap<Int, Clip>()
    private val next = AtomicInteger(1)

    /** {"path", "width", "height", "fps", "bitrate"} → handle. */
    fun begin(args: JSONObject): Int {
        val clip = Clip(
            File(args.getString("path")),
            args.getInt("width"),
            args.getInt("height"),
            args.getInt("fps"),
            args.optInt("bitrate", 6_000_000),
        )
        val handle = next.getAndIncrement()
        clips[handle] = clip
        return handle
    }

    /** Called straight from Rust for each frame. Null when it went well. */
    fun frame(handle: Int, rgb: ByteBuffer, ptsUs: Long): String? = try {
        val clip = clips[handle] ?: throw IllegalStateException("the video clip was already closed")
        clip.frame(rgb, ptsUs)
        null
    } catch (t: Throwable) {
        clips.remove(handle)?.release()
        "Video encoder: ${t.message ?: t.javaClass.simpleName}"
    }

    /** Finishes the clip file. → {"frames", "bytes", "codec"}. */
    fun finish(args: JSONObject): JSONObject {
        val clip = clips.remove(args.getInt("handle"))
            ?: throw IllegalStateException("the video clip was already closed")
        try {
            clip.finish()
        } finally {
            clip.release()
        }
        return JSONObject()
            .put("frames", clip.written)
            .put("bytes", clip.file.length())
            .put("codec", clip.codecName)
    }

    fun cancel(args: JSONObject): Boolean {
        clips.remove(args.getInt("handle"))?.release()
        return true
    }

    /**
     * Joins clip files {"clips": [paths], "out": path, "fps"} into one MP4,
     * copying the encoded video as it is. → {"frames", "duration_us"}.
     */
    fun join(args: JSONObject): JSONObject {
        val paths = args.getJSONArray("clips")
        val out = File(args.getString("out"))
        val frameUs = 1_000_000L / args.getInt("fps")
        out.delete()
        val muxer = MediaMuxer(out.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        var track = -1
        var firstCsd: ByteArray? = null
        var offsetUs = 0L
        var frames = 0
        var buffer = ByteBuffer.allocateDirect(1 shl 20)
        val info = MediaCodec.BufferInfo()
        try {
            for (i in 0 until paths.length()) {
                val extractor = MediaExtractor()
                try {
                    extractor.setDataSource(paths.getString(i))
                    val index = (0 until extractor.trackCount).firstOrNull {
                        extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME) == MIME
                    } ?: throw IllegalStateException("shot ${i + 1} has no video")
                    extractor.selectTrack(index)
                    val format = extractor.getTrackFormat(index)
                    val csd = csd(format)
                    if (track < 0) {
                        track = muxer.addTrack(format)
                        muxer.start()
                        firstCsd = csd
                    }
                    // A shot whose encoder settings differ carries its own
                    // settings in front of its first picture.
                    var prefix = if (csd != null && !csd.contentEquals(firstCsd)) csd else null
                    var lastUs = 0L
                    while (true) {
                        val need = extractor.sampleSize.toInt() + (prefix?.size ?: 0)
                        if (need > buffer.capacity()) buffer = ByteBuffer.allocateDirect(need * 2)
                        buffer.clear()
                        val size = if (prefix != null) {
                            buffer.put(prefix)
                            val n = extractor.readSampleData(buffer, prefix.size)
                            if (n < 0) n else n + prefix.size
                        } else {
                            extractor.readSampleData(buffer, 0)
                        }
                        if (size < 0) break
                        prefix = null
                        val us = extractor.sampleTime
                        val key = extractor.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0
                        buffer.position(0).limit(size)
                        info.set(0, size, offsetUs + us, if (key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
                        muxer.writeSampleData(track, buffer, info)
                        lastUs = maxOf(lastUs, us)
                        frames++
                        extractor.advance()
                    }
                    offsetUs += lastUs + frameUs
                } finally {
                    extractor.release()
                }
            }
            if (track < 0) throw IllegalStateException("there are no shots to join")
            muxer.stop()
        } finally {
            muxer.release()
        }
        return JSONObject().put("frames", frames).put("duration_us", offsetUs)
    }

    private fun csd(format: MediaFormat): ByteArray? {
        val parts = listOf("csd-0", "csd-1").mapNotNull { key ->
            if (format.containsKey(key)) format.getByteBuffer(key)?.let { b ->
                val copy = b.duplicate()
                ByteArray(copy.remaining()).also { copy.get(it) }
            } else null
        }
        return if (parts.isEmpty()) null else parts.reduce { a, b -> a + b }
    }

    /**
     * Opens a video the way a player does and reads its facts, to prove the
     * file is a real, playable film. {"path"} → facts.
     */
    fun probe(args: JSONObject): JSONObject {
        val path = args.getString("path")
        val o = JSONObject().put("bytes", File(path).length())
        val r = MediaMetadataRetriever()
        try {
            r.setDataSource(path)
            fun meta(key: Int) = r.extractMetadata(key)
            o.put("duration_ms", meta(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0)
            o.put("width", meta(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull() ?: 0)
            o.put("height", meta(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull() ?: 0)
            o.put("has_video", meta(MediaMetadataRetriever.METADATA_KEY_HAS_VIDEO) == "yes")
            o.put("mime", meta(MediaMetadataRetriever.METADATA_KEY_MIMETYPE) ?: "")
            meta(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT)?.toIntOrNull()?.let { o.put("frames", it) }
            // Decode one picture from the middle, like a player would.
            val middleUs = o.getLong("duration_ms") * 500
            val bitmap = r.getFrameAtTime(middleUs, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
            o.put("decoded_frame", bitmap != null)
            if (bitmap != null) {
                // Average brightness, so a black or broken picture shows up.
                val small = android.graphics.Bitmap.createScaledBitmap(bitmap, 32, 18, true)
                var sum = 0L
                for (y in 0 until 18) for (x in 0 until 32) {
                    val c = small.getPixel(x, y)
                    sum += ((c shr 16 and 255) + (c shr 8 and 255) + (c and 255)) / 3
                }
                o.put("mean_brightness", sum / (32 * 18))
                small.recycle()
                bitmap.recycle()
            }
        } finally {
            r.release()
        }
        val extractor = MediaExtractor()
        try {
            extractor.setDataSource(path)
            val tracks = JSONArray()
            for (i in 0 until extractor.trackCount) {
                tracks.put(extractor.getTrackFormat(i).getString(MediaFormat.KEY_MIME))
            }
            o.put("tracks", tracks)
        } finally {
            extractor.release()
        }
        return o
    }

    /** One shot being encoded. */
    private class Clip(val file: File, val width: Int, val height: Int, fps: Int, bitrate: Int) {
        private val codec: MediaCodec
        private var muxer: MediaMuxer? = null
        private var track = -1
        private var muxing = false
        private val info = MediaCodec.BufferInfo()
        private var display: EGLDisplay = EGL14.EGL_NO_DISPLAY
        private var context: EGLContext = EGL14.EGL_NO_CONTEXT
        private var surface: EGLSurface = EGL14.EGL_NO_SURFACE
        private var inputSurface: android.view.Surface? = null
        private var program = 0
        private var texture = 0
        /** Kept here: GL reads it at every draw, so it must stay alive. */
        private var vertices: java.nio.FloatBuffer? = null
        private var released = false
        var written = 0
            private set
        val codecName: String

        init {
            file.parentFile?.mkdirs()
            file.delete()
            val format = MediaFormat.createVideoFormat(MIME, width, height).apply {
                setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
                setInteger(MediaFormat.KEY_FRAME_RATE, fps)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
            }
            codec = MediaCodec.createEncoderByType(MIME)
            codecName = codec.name
            try {
                codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                inputSurface = codec.createInputSurface()
                codec.start()
                muxer = MediaMuxer(file.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
                setUpGl()
            } catch (t: Throwable) {
                release()
                throw t
            }
        }

        private fun setUpGl() {
            display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY)
            check(display != EGL14.EGL_NO_DISPLAY) { "no graphics display" }
            val version = IntArray(2)
            check(EGL14.eglInitialize(display, version, 0, version, 1)) { "graphics did not start" }
            val attributes = intArrayOf(
                EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8,
                EGL14.EGL_ALPHA_SIZE, 8,
                EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT,
                EGL_RECORDABLE_ANDROID, 1,
                EGL14.EGL_NONE,
            )
            val configs = arrayOfNulls<EGLConfig>(1)
            val count = IntArray(1)
            check(EGL14.eglChooseConfig(display, attributes, 0, configs, 0, 1, count, 0) && count[0] > 0) {
                "no graphics setting for video"
            }
            context = EGL14.eglCreateContext(
                display, configs[0], EGL14.EGL_NO_CONTEXT,
                intArrayOf(EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE), 0,
            )
            check(context != EGL14.EGL_NO_CONTEXT) { "graphics context failed" }
            surface = EGL14.eglCreateWindowSurface(display, configs[0], inputSurface, intArrayOf(EGL14.EGL_NONE), 0)
            check(surface != EGL14.EGL_NO_SURFACE) { "video surface failed" }
            check(EGL14.eglMakeCurrent(display, surface, surface, context)) { "graphics did not attach" }

            program = linkProgram()
            val ids = IntArray(1)
            GLES20.glGenTextures(1, ids, 0)
            texture = ids[0]
            GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, texture)
            GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR)
            GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR)
            GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE)
            GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE)
            GLES20.glPixelStorei(GLES20.GL_UNPACK_ALIGNMENT, 1)
            GLES20.glTexImage2D(
                GLES20.GL_TEXTURE_2D, 0, GLES20.GL_RGB, width, height, 0,
                GLES20.GL_RGB, GLES20.GL_UNSIGNED_BYTE, null,
            )
            GLES20.glViewport(0, 0, width, height)
            GLES20.glUseProgram(program)
            // Picture rows run top to bottom; GL's y runs bottom to top.
            val quad = floatArrayOf(
                -1f, -1f, 0f, 1f,
                1f, -1f, 1f, 1f,
                -1f, 1f, 0f, 0f,
                1f, 1f, 1f, 0f,
            )
            val vertices = ByteBuffer.allocateDirect(quad.size * 4).order(ByteOrder.nativeOrder()).asFloatBuffer()
            vertices.put(quad).position(0)
            this.vertices = vertices
            val pos = GLES20.glGetAttribLocation(program, "pos")
            val uv = GLES20.glGetAttribLocation(program, "uv")
            GLES20.glEnableVertexAttribArray(pos)
            GLES20.glVertexAttribPointer(pos, 2, GLES20.GL_FLOAT, false, 16, vertices)
            vertices.position(2)
            GLES20.glEnableVertexAttribArray(uv)
            GLES20.glVertexAttribPointer(uv, 2, GLES20.GL_FLOAT, false, 16, vertices)
            GLES20.glUniform1i(GLES20.glGetUniformLocation(program, "picture"), 0)
            glCheck("set up")
        }

        fun frame(rgb: ByteBuffer, ptsUs: Long) {
            check(rgb.capacity() >= width * height * 3) { "frame is too small" }
            drain(false)
            rgb.position(0)
            GLES20.glTexSubImage2D(
                GLES20.GL_TEXTURE_2D, 0, 0, 0, width, height,
                GLES20.GL_RGB, GLES20.GL_UNSIGNED_BYTE, rgb,
            )
            GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
            glCheck("draw")
            EGLExt.eglPresentationTimeANDROID(display, surface, ptsUs * 1000)
            check(EGL14.eglSwapBuffers(display, surface)) { "frame was not accepted (${EGL14.eglGetError()})" }
            written++
            drain(false)
        }

        fun finish() {
            codec.signalEndOfInputStream()
            drain(true)
            check(muxing) { "the encoder gave no video" }
            muxer?.stop()
            muxing = false
        }

        /** Moves finished video out of the encoder into the file. */
        private fun drain(toEnd: Boolean) {
            var waits = 0
            while (true) {
                val index = codec.dequeueOutputBuffer(info, if (toEnd) 10_000 else 0)
                when {
                    index == MediaCodec.INFO_TRY_AGAIN_LATER -> {
                        if (!toEnd) return
                        // 10 s without output at the end: the encoder is stuck.
                        if (++waits > 1_000) throw IllegalStateException("the encoder stopped answering")
                    }
                    index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        check(!muxing) { "the video format changed twice" }
                        val m = muxer ?: throw IllegalStateException("the video file is closed")
                        track = m.addTrack(codec.outputFormat)
                        m.start()
                        muxing = true
                    }
                    index >= 0 -> {
                        val data = codec.getOutputBuffer(index)
                        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) info.size = 0
                        if (info.size > 0 && data != null) {
                            check(muxing) { "video came before its format" }
                            data.position(info.offset).limit(info.offset + info.size)
                            muxer?.writeSampleData(track, data, info)
                        }
                        codec.releaseOutputBuffer(index, false)
                        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
                        waits = 0
                    }
                }
            }
        }

        fun release() {
            if (released) return
            released = true
            if (display != EGL14.EGL_NO_DISPLAY) {
                EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT)
                if (surface != EGL14.EGL_NO_SURFACE) EGL14.eglDestroySurface(display, surface)
                if (context != EGL14.EGL_NO_CONTEXT) EGL14.eglDestroyContext(display, context)
                // No eglTerminate: the display is shared with the app's own
                // screen drawing; only this clip's context and surface go.
                EGL14.eglReleaseThread()
            }
            runCatching { codec.stop() }
            runCatching { codec.release() }
            inputSurface?.release()
            runCatching { if (muxing) muxer?.stop() }
            runCatching { muxer?.release() }
            muxer = null
        }

        private fun glCheck(what: String) {
            val e = GLES20.glGetError()
            check(e == GLES20.GL_NO_ERROR) { "graphics error $e ($what)" }
        }

        private fun linkProgram(): Int {
            fun shader(type: Int, source: String): Int {
                val s = GLES20.glCreateShader(type)
                GLES20.glShaderSource(s, source)
                GLES20.glCompileShader(s)
                val ok = IntArray(1)
                GLES20.glGetShaderiv(s, GLES20.GL_COMPILE_STATUS, ok, 0)
                check(ok[0] != 0) { "shader: ${GLES20.glGetShaderInfoLog(s)}" }
                return s
            }
            val p = GLES20.glCreateProgram()
            GLES20.glAttachShader(p, shader(GLES20.GL_VERTEX_SHADER, VERTEX))
            GLES20.glAttachShader(p, shader(GLES20.GL_FRAGMENT_SHADER, FRAGMENT))
            GLES20.glLinkProgram(p)
            val ok = IntArray(1)
            GLES20.glGetProgramiv(p, GLES20.GL_LINK_STATUS, ok, 0)
            check(ok[0] != 0) { "shader link: ${GLES20.glGetProgramInfoLog(p)}" }
            return p
        }
    }

    private const val EGL_RECORDABLE_ANDROID = 0x3142

    private const val VERTEX = """
        attribute vec2 pos;
        attribute vec2 uv;
        varying vec2 v;
        void main() { v = uv; gl_Position = vec4(pos, 0.0, 1.0); }
    """

    private const val FRAGMENT = """
        precision mediump float;
        varying vec2 v;
        uniform sampler2D picture;
        void main() { gl_FragColor = vec4(texture2D(picture, v).rgb, 1.0); }
    """
}
