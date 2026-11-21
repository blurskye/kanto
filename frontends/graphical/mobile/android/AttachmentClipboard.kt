package dev.dioxus.main

import android.app.Activity
import android.content.ClipboardManager
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import org.json.JSONArray
import org.json.JSONObject

/** Explicit attachment acquisition, never text coercion or editor paste. One
 * callback owns all descriptors; Rust takes each once and closes leftovers. */
class AttachmentClipboard(private val activity: Activity) {
    private val pending = ArrayList<ParcelFileDescriptor?>()
    fun acquire(): String {
        close()
        val manager = activity.getSystemService(ClipboardManager::class.java)
            ?: throw IllegalStateException("Clipboard service unavailable")
        val clip = manager.primaryClip ?: return "null"
        if (clip.itemCount > 32) throw IllegalStateException("Clipboard attachment limit exceeded")
        val rows = JSONArray()
        try {
            for (index in 0 until clip.itemCount) {
                val uri = clip.getItemAt(index).uri ?: continue
                // No pasted text-as-path, arbitrary URL download or file:// read.
                if (uri.scheme != "content") throw IllegalStateException("Unsupported clipboard URI")
                val resolver = activity.contentResolver
                val descriptor = resolver.openFileDescriptor(uri, "r")
                    ?: throw IllegalStateException("Clipboard attachment access unavailable")
                pending.add(descriptor)
                val size = descriptor.statSize
                if (size < 0) throw IllegalStateException("Clipboard attachment size is unknown")
                val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                    if (it.moveToFirst()) it.getString(0) else null
                } ?: throw IllegalStateException("Clipboard attachment metadata unavailable")
                rows.put(JSONObject().put("name", name).put("content_type", resolver.getType(uri) ?: "application/octet-stream").put("size", size))
            }
            return if (rows.length() == 0) "null" else rows.toString()
        } catch (error: Exception) {
            close()
            throw error // JNI reports a fixed redacted failure, never this payload.
        }
    }
    fun takeDescriptor(index: Int): Int {
        val descriptor = pending.getOrNull(index) ?: return -1
        pending[index] = null
        return descriptor.use { it.detachFd() }
    }
    fun close() {
        var failure: Exception? = null
        for (descriptor in pending) {
            try { descriptor?.close() } catch (error: Exception) { failure = error }
        }
        pending.clear()
        failure?.let { throw it }
    }
}
