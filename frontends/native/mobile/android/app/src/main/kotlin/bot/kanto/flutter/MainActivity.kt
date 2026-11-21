package bot.kanto.flutter

import android.app.Dialog
import android.content.Context
import android.graphics.Color
import android.os.Bundle
import android.view.Gravity
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.MediaController
import android.widget.VideoView
import java.io.File
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/** Native entry points of the Kanto bridge library. */
object KantoNative {
    init {
        System.loadLibrary("kanto_mobile_bridge")
    }

    /** Hands the application context to the Rust crates that need it. */
    @JvmStatic
    external fun initialize(context: Context)
}

class MainActivity : FlutterActivity() {
    private var notifications: PhoneNotifications? = null
    private var browserAudio: BrowserAudio? = null
    private var dictation: Dictation? = null
    private var videoDialog: Dialog? = null
    private var videoView: VideoView? = null

    override fun onPause() {
        browserAudio?.stop()
        dictation?.cancel()
        videoView?.pause()
        super.onPause()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        notifications?.permissionResult(requestCode)
    }

    override fun onDestroy() {
        notifications?.dispose()
        browserAudio?.stop()
        dictation?.cancel()
        videoDialog?.dismiss()
        super.onDestroy()
    }

    private fun playVideo(path: String?, name: String?, result: MethodChannel.Result) {
        if (videoDialog != null) {
            result.error("video_busy", "A video is already open.", null)
            return
        }
        val file = path?.let { File(it).canonicalFile }
        if (file == null || !file.isFile || !file.path.startsWith(cacheDir.canonicalPath + File.separator)) {
            result.error("video_path", "The video file is unavailable.", null)
            return
        }
        val dialog = Dialog(this, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
        val root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        val video = VideoView(this)
        val controls = MediaController(this)
        controls.setAnchorView(root)
        video.setMediaController(controls)
        root.addView(video, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        val close = ImageButton(this).apply {
            contentDescription = "Close preview"
            setImageResource(android.R.drawable.ic_menu_close_clear_cancel)
            setColorFilter(Color.WHITE)
            setBackgroundColor(Color.TRANSPARENT)
            setOnClickListener { dialog.dismiss() }
        }
        val touch = (48 * resources.displayMetrics.density).toInt()
        root.addView(close, FrameLayout.LayoutParams(touch, touch, Gravity.TOP or Gravity.END))
        dialog.setContentView(root)
        var error: String? = null
        dialog.setOnDismissListener {
            video.stopPlayback()
            videoDialog = null
            videoView = null
            if (error == null) result.success(null)
            else result.error("video_playback", error, null)
        }
        video.setOnErrorListener { _, _, _ ->
            error = "Android could not play this video format."
            dialog.dismiss()
            true
        }
        video.setOnPreparedListener {
            video.start()
            controls.show()
        }
        videoDialog = dialog
        videoView = video
        dialog.setTitle(name ?: "Video")
        dialog.show()
        dialog.window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        video.setVideoPath(file.path)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        KantoNative.initialize(applicationContext)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        dictation?.permissionResult(requestCode, grantResults)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        notifications = PhoneNotifications(this, flutterEngine.dartExecutor.binaryMessenger)
        browserAudio = BrowserAudio(applicationContext, flutterEngine.dartExecutor.binaryMessenger)
        dictation = Dictation(this, flutterEngine.dartExecutor.binaryMessenger)
        ClipboardFiles(this, flutterEngine.dartExecutor.binaryMessenger)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "bot.kanto.flutter/media")
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "cacheDir" -> result.success(cacheDir.canonicalPath)
                    "playVideo" -> playVideo(call.argument<String>("path"), call.argument<String>("name"), result)
                    "closeVideo" -> {
                        videoDialog?.dismiss()
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            }
        // The private files directory comes from the Activity itself. Pairings and
        // saved machines are stored there, and the Rust side accepts no other path.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "bot.kanto.flutter/files")
            .setMethodCallHandler { call, result ->
                if (call.method == "filesDir") {
                    result.success(filesDir.canonicalPath)
                } else {
                    result.notImplemented()
                }
            }
    }
}
