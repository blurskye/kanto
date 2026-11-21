package bot.kanto.flutter

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioManager
import android.os.Build
import android.media.MediaRecorder
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel
import java.io.File

/** One microphone recording, private to this Activity. No provider credentials. */
class Dictation(private val activity: Activity, messenger: BinaryMessenger) {
    private var recorder: MediaRecorder? = null
    private var file: File? = null
    private val routes = AudioRoutes(activity.getSystemService(Context.AUDIO_SERVICE) as AudioManager, true)
    private var preferredInput: String? = null
    private fun actual() = if (Build.VERSION.SDK_INT >= 28) recorder?.routedDevice else null

    private var permission: MethodChannel.Result? = null

    init {
        MethodChannel(messenger, "bot.kanto.flutter/dictation").setMethodCallHandler { call, result ->
            try {
                when (call.method) {
                    "routes" -> result.success(routes.snapshot(actual()))
                    "selectRoute" -> {
                        preferredInput = (call.arguments as? String)?.takeIf { it.length <= 256 }
                        if (Build.VERSION.SDK_INT >= 28) recorder?.setPreferredDevice(routes.find(preferredInput))
                        result.success(routes.snapshot(actual()))
                    }
                    "start" -> {
                        if (call.arguments is Map<*, *>) {
                            preferredInput = call.argument<String>("preferredRoute")?.takeIf { it.length <= 256 }
                        }
                        check(recorder == null && permission == null) { "A recording is already active." }
                        if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                            permission = result
                            activity.requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQUEST)
                        } else {
                            start()
                            result.success(routes.snapshot(actual()))
                        }
                    }
                    "stop" -> {
                        val current = recorder ?: error("The recording ended when the app left the foreground.")
                        current.stop()
                        current.release()
                        recorder = null
                        val bytes = file!!.readBytes()
                        cancel()
                        result.success(bytes)
                    }
                    "cancel" -> { cancel(); result.success(null) }
                    else -> result.notImplemented()
                }
            } catch (error: Exception) {
                cancel()
                result.error("dictation", error.message, null)
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun start() {
        val output = File.createTempFile("dictation-", ".m4a", activity.cacheDir)
        file = output
        val capture = MediaRecorder()
        recorder = capture
        capture.setAudioSource(MediaRecorder.AudioSource.MIC)
        capture.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
        capture.setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
        capture.setAudioSamplingRate(24000)
        capture.setAudioEncodingBitRate(64000)
        capture.setOutputFile(output.absolutePath)
        capture.prepare()
        if (Build.VERSION.SDK_INT >= 28) capture.setPreferredDevice(routes.find(preferredInput))
        capture.start()
    }

    fun permissionResult(requestCode: Int, results: IntArray) {
        if (requestCode != REQUEST) return
        val result = permission ?: return
        permission = null
        try {
            check(results.isNotEmpty() && results[0] == PackageManager.PERMISSION_GRANTED) { "Microphone permission was denied." }
            start()
            result.success(routes.snapshot(actual()))
        } catch (error: Exception) {
            cancel()
            result.error("dictation", error.message, null)
        }
    }

    fun cancel() {
        try { recorder?.release() } finally {
            recorder = null
            file?.delete()
            file = null
        }
        permission?.error("dictation", "Recording cancelled.", null)
        permission = null
    }

    companion object { private const val REQUEST = 723 }
}
