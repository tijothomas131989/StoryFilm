package app.storyfilm

import android.app.ActivityManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.StatFs
import android.view.WindowManager
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The one door from Rust to Android. Rust calls
 * [StoryFilmApp.bridge] with a command name and JSON arguments and gets
 * JSON back: {"ok": …} or {"error": "words a person can read"}.
 *
 * Only [Downloader] touches the network (checked by ci/check-network-rule.py).
 */
object Bridge {
    fun call(app: StoryFilmApp, command: String, json: String): String =
        try {
            val args = if (json.isBlank()) JSONObject() else JSONObject(json)
            val result: Any = when (command) {
                "device" -> device(app)
                "heat" -> heat(app)
                "copy" -> copy(app, args.getString("text"))
                "keep_screen_on" -> keepScreenOn(app, args.getBoolean("on"))
                "last_exit" -> lastExit(app)
                "download_start" -> Downloader.start(app, args)
                "download_status" -> Downloader.status(args.getString("id"))
                "download_cancel" -> Downloader.cancel(args.getString("id"))
                "encoder_begin" -> FilmEncoder.begin(args)
                "encoder_finish" -> FilmEncoder.finish(args)
                "encoder_cancel" -> FilmEncoder.cancel(args)
                "film_join" -> FilmEncoder.join(args)
                "video_probe" -> FilmEncoder.probe(args)
                "caption" -> Captions.paint(args)
                "caption_check" -> Captions.check()
                "pick_pictures" -> Pictures.pick(app, args)
                "pick_status" -> Pictures.status()
                "test_pictures" -> Pictures.testPictures(app, args)
                "play_video" -> FilmFiles.play(app, args)
                "share_video" -> FilmFiles.share(app, args)
                "save_video" -> FilmFiles.save(app, args)
                "save_status" -> FilmFiles.saveStatus()
                "film_service_start" -> RenderService.start(app, args)
                "film_service_update" -> RenderService.update(app, args)
                "film_service_stop" -> RenderService.stop(app, args)
                "ask_notifications" -> askNotifications(app)
                "folder_pick" -> ModelFolder.pickFolder(app)
                "folder_pick_status" -> ModelFolder.folderStatus()
                "folder_check" -> ModelFolder.check(app, args)
                "folder_list" -> ModelFolder.list(app, args)
                "files_pick" -> ModelFolder.pickFiles(app)
                "files_pick_status" -> ModelFolder.filesStatus()
                "doc_info" -> ModelFolder.info(app, android.net.Uri.parse(args.getString("uri")))
                "doc_open" -> ModelFolder.open(app, args)
                "doc_create" -> ModelFolder.create(app, args)
                "doc_rename" -> ModelFolder.rename(app, args)
                "doc_delete" -> ModelFolder.delete(app, args)
                "doc_release" -> ModelFolder.release(app, args)
                else -> throw IllegalArgumentException("unknown command $command")
            }
            JSONObject().put("ok", result).toString()
        } catch (t: Throwable) {
            JSONObject().put("error", t.message ?: t.javaClass.simpleName).toString()
        }

    private fun device(app: Context): JSONObject {
        val am = app.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val mem = ActivityManager.MemoryInfo().also { am.getMemoryInfo(it) }
        val stat = StatFs(app.filesDir.path)
        val o = JSONObject()
            .put("manufacturer", Build.MANUFACTURER)
            .put("brand", Build.BRAND)
            .put("model", Build.MODEL)
            .put("device", Build.DEVICE)
            .put("hardware", Build.HARDWARE)
            .put("board", Build.BOARD)
            .put("android_release", Build.VERSION.RELEASE)
            .put("android_sdk", Build.VERSION.SDK_INT)
            .put("abis", JSONArray(Build.SUPPORTED_ABIS.toList()))
            .put("ram_total_bytes", mem.totalMem)
            .put("ram_available_bytes", mem.availMem)
            .put("storage_free_bytes", stat.availableBytes)
            .put("storage_total_bytes", stat.totalBytes)
            .put("files_dir", app.filesDir.path)
        if (Build.VERSION.SDK_INT >= 31) {
            o.put("soc_manufacturer", Build.SOC_MANUFACTURER)
            o.put("soc_model", Build.SOC_MODEL)
        }
        return o
    }

    private fun heat(app: Context): JSONObject {
        val o = JSONObject()
        val pm = app.getSystemService(Context.POWER_SERVICE) as PowerManager
        if (Build.VERSION.SDK_INT >= 29) o.put("thermal_status", pm.currentThermalStatus)
        if (Build.VERSION.SDK_INT >= 30) {
            val headroom = pm.getThermalHeadroom(10)
            if (!headroom.isNaN()) o.put("headroom", headroom.toDouble())
        }
        val battery = app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        if (battery != null) {
            val tenths = battery.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE)
            if (tenths != Int.MIN_VALUE) o.put("battery_c", tenths / 10.0)
            val level = battery.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
            val scale = battery.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
            if (level >= 0 && scale > 0) o.put("battery_percent", level * 100 / scale)
            o.put("charging", battery.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0)
        }
        return o
    }

    private fun copy(app: Context, text: String): Boolean = onMainThread {
        val cm = app.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        cm.setPrimaryClip(ClipData.newPlainText("StoryFilm", text))
        true
    }

    private fun keepScreenOn(app: StoryFilmApp, on: Boolean): Boolean = onMainThread {
        // Remembered, so it is applied again when the app comes back.
        app.keepScreenOn = on
        val activity = app.currentActivity() ?: return@onMainThread false
        applyKeepScreenOn(activity, on)
        true
    }

    fun applyKeepScreenOn(activity: android.app.Activity, on: Boolean) {
        if (on) {
            activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    /**
     * Why the app's main process last ended (Android 11+), so a test that
     * Android killed for memory is noticed on the next start.
     */
    private fun lastExit(app: Context): JSONObject {
        val o = JSONObject().put("reason", -1)
        if (Build.VERSION.SDK_INT < 30) return o
        val am = app.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val e = am.getHistoricalProcessExitReasons(app.packageName, 0, 10)
            .firstOrNull { it.processName == app.packageName } ?: return o
        return o.put("reason", e.reason)
            .put("status", e.status)
            .put("timestamp_ms", e.timestamp)
            .put("pss_kb", e.pss)
            .put("rss_kb", e.rss)
            .put("importance", e.importance)
            .put("description", e.description ?: "")
    }

    /**
     * Asks once for permission to show the film progress notification
     * (Android 13+). Rendering works without it; only the notice is hidden.
     */
    private fun askNotifications(app: StoryFilmApp): Boolean {
        if (Build.VERSION.SDK_INT < 33) return true
        val perm = android.Manifest.permission.POST_NOTIFICATIONS
        if (app.checkSelfPermission(perm) == android.content.pm.PackageManager.PERMISSION_GRANTED) return true
        val activity = app.currentActivity() ?: return false
        activity.runOnUiThread { activity.requestPermissions(arrayOf(perm), 4103) }
        return false
    }

    /** Runs [work] on Android's main thread and waits (at most 5 s). */
    private fun <T> onMainThread(work: () -> T): T {
        if (Looper.myLooper() == Looper.getMainLooper()) return work()
        var result: Result<T>? = null
        val done = CountDownLatch(1)
        Handler(Looper.getMainLooper()).post {
            result = runCatching(work)
            done.countDown()
        }
        if (!done.await(5, TimeUnit.SECONDS)) throw IllegalStateException("the screen did not answer")
        return result!!.getOrThrow()
    }
}
