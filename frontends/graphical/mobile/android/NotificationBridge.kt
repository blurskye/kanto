package dev.dioxus.main

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import androidx.annotation.Keep

/** Native API only. Channel settings are OS-owned and cannot be overwritten by a preference. */
@Keep
class NotificationBridge(private val activity: Activity) {
    private val manager = activity.getSystemService(NotificationManager::class.java)
    @Keep fun permission(): Int {
        if (Build.VERSION.SDK_INT >= 33 && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return 1
        if (!manager.areNotificationsEnabled()) return 2
        return 0
    }
    // Only explicit UI action calls this. The caller re-reads actual permission
    // on foreground/Refresh; launching a prompt is not permission success.
    @Keep fun requestPermission() {
        if (Build.VERSION.SDK_INT >= 33 && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED)
            activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 8701)
    }
    @Keep fun openSettings() {
        activity.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName))
    }
    @Keep fun localMinute(): Int {
        val now = java.util.Calendar.getInstance()
        return now.get(java.util.Calendar.HOUR_OF_DAY) * 60 + now.get(java.util.Calendar.MINUTE)
    }
    @Keep fun post(body: String, sound: Boolean): Boolean {
        if (permission() != 0 || activity.isDestroyed || activity.isFinishing) return false
        val channelId = if (sound) "kanto-events-audible-v1" else "kanto-events-quiet-v1"
        if (Build.VERSION.SDK_INT >= 26) {
            val channel = NotificationChannel(channelId, if (sound) "Kanto activity" else "Kanto activity (silent)", NotificationManager.IMPORTANCE_DEFAULT)
            channel.description = "Committed run, attention, schedule and provider quota events; only while Kanto is running and connected."
            if (!sound) { channel.setSound(null, null); channel.enableVibration(false) }
            manager.createNotificationChannel(channel)
            if (manager.getNotificationChannel(channelId)?.importance == NotificationManager.IMPORTANCE_NONE) return false
        }
        // Explicit application activity only; no inference/approval/reset/deep-link action.
        val launch = Intent(activity, activity.javaClass).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val tap = PendingIntent.getActivity(activity, 8701, launch, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        @Suppress("DEPRECATION")
        val builder = if (Build.VERSION.SDK_INT >= 26) Notification.Builder(activity, channelId) else Notification.Builder(activity)
        builder.setSmallIcon(android.R.drawable.ic_dialog_info).setContentTitle("Kanto Bot").setContentText(body)
            .setContentIntent(tap).setAutoCancel(true).setOnlyAlertOnce(false)
        if (Build.VERSION.SDK_INT < 26) {
            if (sound) builder.setDefaults(Notification.DEFAULT_SOUND) else builder.setSound(null)
        }
        // Replace one informational slot rather than retaining sensitive identifiers.
        manager.notify("kanto-committed-events", 8701, builder.build())
        return true
    }
}
