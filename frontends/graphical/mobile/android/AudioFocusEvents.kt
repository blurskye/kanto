package dev.dioxus.main

import android.media.AudioManager
import androidx.annotation.Keep
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/** Bounded transport of OS callbacks. Rust owns the playback lease and policy. */
@Keep
class AudioFocusEvents : AudioManager.OnAudioFocusChangeListener {
    private val events = LinkedBlockingQueue<Int>(8)
    private var closed = false

    @Synchronized override fun onAudioFocusChange(change: Int) {
        if (closed) return
        if (!events.offer(change)) {
            // Zero is transport closure, not an Android focus value. A lost
            // callback closes this subscription instead of hiding the gap.
            closed = true
            events.clear()
            events.offer(0)
        }
    }

    // The timeout only bounds native cleanup if JNI close fails. Events are
    // queued by OS callbacks, never discovered by polling another service.
    @Keep fun next(): Int = events.poll(100, TimeUnit.MILLISECONDS) ?: Int.MIN_VALUE

    @Keep @Synchronized fun close() {
        closed = true
        events.clear()
        events.offer(0)
    }
}
