package app.storyfilm

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import org.json.JSONObject

/**
 * Keeps StoryFilm alive while a film is made, so rendering goes on when
 * the person leaves the app or the screen turns off. Shows the progress
 * in a notification, and a "film ready" notice at the end.
 *
 * The work itself runs in Rust on its own thread; this service only tells
 * Android "this app is busy for the person" (a foreground service) and
 * keeps the processor awake (a partial wake lock, never the screen).
 */
class RenderService : Service() {
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val n = build(this, intent?.getStringExtra("title") ?: "Making your film",
            intent?.getStringExtra("text") ?: "", -1, true)
        if (Build.VERSION.SDK_INT >= 35) {
            startForeground(ONGOING, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROCESSING)
        } else if (Build.VERSION.SDK_INT >= 29) {
            startForeground(ONGOING, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(ONGOING, n)
        }
        if (wakeLock == null) {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "StoryFilm:render").apply {
                setReferenceCounted(false)
                // Never longer than 3 hours, even if something goes wrong.
                acquire(3 * 60 * 60 * 1000L)
            }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        wakeLock?.let { if (it.isHeld) it.release() }
        wakeLock = null
        super.onDestroy()
    }

    companion object {
        private const val CHANNEL = "film"
        private const val ONGOING = 7
        private const val READY = 8
        @Volatile private var started = false

        /** {"title", "text"} */
        fun start(app: Context, args: JSONObject): Boolean {
            channel(app)
            app.getSystemService(NotificationManager::class.java).cancel(READY)
            val intent = Intent(app, RenderService::class.java)
                .putExtra("title", args.optString("title", "Making your film"))
                .putExtra("text", args.optString("text", ""))
            app.startForegroundService(intent)
            started = true
            return true
        }

        /** {"title", "text", "progress" 0 to 1000, or -1} */
        fun update(app: Context, args: JSONObject): Boolean {
            if (!started) return false
            val n = build(app, args.optString("title", "Making your film"), args.optString("text", ""),
                args.optInt("progress", -1), true)
            app.getSystemService(NotificationManager::class.java).notify(ONGOING, n)
            return true
        }

        /** {"title", "text"}: ends the service and leaves a notice. */
        fun stop(app: Context, args: JSONObject): Boolean {
            app.stopService(Intent(app, RenderService::class.java))
            started = false
            val title = args.optString("title", "")
            if (title.isNotEmpty()) {
                val n = build(app, title, args.optString("text", ""), -1, false)
                app.getSystemService(NotificationManager::class.java).notify(READY, n)
            }
            return true
        }

        private fun channel(app: Context) {
            val nm = app.getSystemService(NotificationManager::class.java)
            if (nm.getNotificationChannel(CHANNEL) == null) {
                nm.createNotificationChannel(
                    NotificationChannel(CHANNEL, "Making films", NotificationManager.IMPORTANCE_LOW).apply {
                        description = "Progress while StoryFilm makes a film"
                        setShowBadge(false)
                    },
                )
            }
        }

        private fun build(app: Context, title: String, text: String, progress: Int, ongoing: Boolean): Notification {
            channel(app)
            val open = PendingIntent.getActivity(
                app, 0,
                Intent(app, LaunchActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            return Notification.Builder(app, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(title)
                .setContentText(text)
                .setContentIntent(open)
                .setOngoing(ongoing)
                .setOnlyAlertOnce(true)
                .setAutoCancel(!ongoing)
                .setCategory(Notification.CATEGORY_PROGRESS)
                .apply {
                    if (ongoing) setProgress(1000, progress.coerceIn(0, 1000), progress < 0)
                    if (ongoing && Build.VERSION.SDK_INT >= 31) {
                        setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
                    }
                }
                .build()
        }
    }
}
