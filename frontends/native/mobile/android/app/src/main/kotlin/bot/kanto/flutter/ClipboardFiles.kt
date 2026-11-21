package bot.kanto.flutter

import android.app.Activity
import android.content.ClipboardManager
import android.content.Context
import android.content.ContentResolver
import android.content.ClipData
import android.provider.OpenableColumns
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicBoolean

/** Only entered directly from a composer Paste gesture. */
internal class ClipboardFiles(activity: Activity, messenger: BinaryMessenger) {
    private val busy = AtomicBoolean()
    init {
        MethodChannel(messenger, "bot.kanto.flutter/clipboard_files").setMethodCallHandler { call, result ->
            when {
                call.method != "paste" -> result.notImplemented()
                !activity.hasWindowFocus() || !busy.compareAndSet(false, true) -> result.success(null)
                else -> {
                    val clip = try {
                        (activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).primaryClip
                    } catch (_: Exception) { null }
                    if (clip == null) {
                        busy.set(false)
                        result.success(null)
                    } else Thread {
                        val reply = try { read(activity.contentResolver, clip) } catch (_: Exception) { null }
                        activity.runOnUiThread {
                            busy.set(false)
                            result.success(reply)
                        }
                    }.start()
                }
            }
        }
    }

    private fun read(resolver: ContentResolver, clip: ClipData): Map<String, Any?>? {
        val entries = (0 until minOf(clip.itemCount, 8)).map { clip.getItemAt(it) }
        val content = entries.mapNotNull { it.uri }.filter { it.scheme == ContentResolver.SCHEME_CONTENT }.distinct()
        // Avoid falling back to Flutter's text coercion for a URI-only clip.
        if (entries.none { it.uri != null }) return null
        val text = entries.firstNotNullOfOrNull { it.text?.toString() }?.take(1_000_000)
        val files = mutableListOf<Map<String, Any>>()
        var remaining = 12 * 1024 * 1024
        try {
            if (clip.itemCount <= 8) for (uri in content) {
                val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                    ?.use { cursor -> if (cursor.moveToFirst()) cursor.getString(0) else null }
                    ?.substringAfterLast('/')?.substringAfterLast('\\')?.trim()?.take(240)
                    ?.takeIf { it.isNotEmpty() && it != "." && it != ".." && it.none(Char::isISOControl) }
                    ?: throw IllegalArgumentException()
                val mime = resolver.getType(uri)?.takeIf { it.length <= 128 && it.contains('/') && it.none(Char::isISOControl) }
                    ?: "application/octet-stream"
                val bytes = resolver.openInputStream(uri)?.use { stream ->
                    val out = ByteArrayOutputStream()
                    val chunk = ByteArray(8192)
                    while (true) {
                        val count = stream.read(chunk)
                        if (count <= 0) break
                        require(count <= remaining)
                        remaining -= count
                        out.write(chunk, 0, count)
                    }
                    out.toByteArray()
                } ?: throw IllegalArgumentException()
                files.add(mapOf("name" to name, "mime" to mime, "bytes" to bytes))
            }
        } catch (_: Exception) {
            files.clear()
        }
        return mapOf("text" to text, "files" to files)
    }
}
