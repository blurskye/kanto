package bot.kanto.flutter

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel

/** Android permission and delivery for the Flutter client's daemon reader. */
class PhoneNotifications(private val activity: MainActivity, messenger: BinaryMessenger) {
    private val manager = activity.getSystemService(NotificationManager::class.java)
    private var request: MethodChannel.Result? = null

    init {
        manager.createNotificationChannel(NotificationChannel("kanto-silent", "Kanto (silent)", NotificationManager.IMPORTANCE_DEFAULT).apply { setSound(null, null) })
        manager.createNotificationChannel(NotificationChannel("kanto-sound", "Kanto", NotificationManager.IMPORTANCE_DEFAULT))
        MethodChannel(messenger, "bot.kanto.flutter/notifications").setMethodCallHandler { call, result ->
            when (call.method) {
                "permission" -> result.success(permission())
                "request" -> {
                    if (Build.VERSION.SDK_INT >= 33 && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                        if (request != null) result.error("busy", "Permission request already open.", null)
                        else {
                            request = result
                            activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 2401)
                        }
                    } else result.success(permission())
                }
                "settings" -> {
                    activity.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName))
                    result.success(null)
                }
                "show" -> {
                    if (permission() != "granted") result.error("denied", "Notifications are turned off in Android settings.", null)
                    else try {
                        val id = call.argument<String>("id") ?: throw IllegalArgumentException("Missing notification ID")
                        val intent = Intent(activity, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                        val pending = PendingIntent.getActivity(activity, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
                        val channel = if (call.argument<Boolean>("sound") == true) "kanto-sound" else "kanto-silent"
                        manager.notify(id, 0, Notification.Builder(activity, channel)
                            .setSmallIcon(android.R.drawable.ic_dialog_info)
                            .setContentTitle(call.argument<String>("title"))
                            .setContentText(call.argument<String>("body"))
                            .setContentIntent(pending).setAutoCancel(true).build())
                        result.success(null)
                    } catch (e: Exception) { result.error("delivery", e.message, null) }
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun permission(): String {
        if (manager.areNotificationsEnabled()) return "granted"
        if (Build.VERSION.SDK_INT >= 33 && (!activity.getPreferences(0).getBoolean("notification-requested", false) || activity.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS))) return "denied"
        return "settings"
    }

    fun permissionResult(code: Int) {
        if (code != 2401) return
        activity.getPreferences(0).edit().putBoolean("notification-requested", true).apply()
        request?.success(permission())
        request = null
    }

    fun dispose() {
        request?.error("closed", "Permission request closed.", null)
        request = null
    }
}
