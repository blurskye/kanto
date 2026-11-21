package dev.dioxus.main

import android.media.MediaDataSource
import java.io.IOException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/** One decoder read and one Rust waiter. No network or UI-thread blocking here. */
internal class VideoSource(private val length: Long) : MediaDataSource() {
    private data class Read(val ticket: Long, val offset: Long, val reply: CompletableFuture<ByteArray>, var delivered: Boolean = false)
    private val lock = Any()
    private var closed = false
    private var sequence = 0L
    private var pending: Read? = null
    private var waiter: CompletableFuture<String>? = null
    @Volatile var buffering: ((Boolean) -> Unit)? = null
    private var lastOffset = -1L
    private var lastBytes = ByteArray(0)
    override fun getSize(): Long = length

    @androidx.annotation.Keep
    fun next(): CompletableFuture<String> = synchronized(lock) {
        if (closed) return@synchronized CompletableFuture.completedFuture("null")
        check(waiter == null)
        val read = pending
        if (read != null && !read.delivered) {
            read.delivered = true
            CompletableFuture.completedFuture("[${read.ticket},${read.offset}]")
        } else CompletableFuture<String>().also { waiter = it }
    }
    @androidx.annotation.Keep
    fun complete(ticket: Long, bytes: ByteArray?) = synchronized(lock) {
        val read = pending
        if (read != null && read.ticket == ticket && !closed) {
            if (bytes == null) read.reply.completeExceptionally(IOException("Video read unavailable"))
            else read.reply.complete(bytes)
        }
        Unit
    }
    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
        if (position < 0 || offset < 0 || size < 0 || offset > buffer.size - size) throw IOException("Invalid video read")
        if (size == 0) return 0
        if (position >= length) return -1
        val base = position / CHUNK * CHUNK
        val cached = synchronized(lock) {
            if (closed) throw IOException("Video closed")
            if (lastOffset == base) lastBytes else null
        }
        val bytes = cached ?: run {
            val read = synchronized(lock) {
                if (closed || pending != null) throw IOException("Video read unavailable")
                Read(++sequence, base, CompletableFuture()).also {
                    pending = it
                    waiter?.let { next ->
                        waiter = null; it.delivered = true
                        next.complete("[${it.ticket},${it.offset}]")
                    }
                }
            }
            buffering?.invoke(true)
            try {
                val result = read.reply.get(20, TimeUnit.SECONDS)
                if (result.size.toLong() != minOf(CHUNK, length - base)) throw IOException("Incomplete video read")
                synchronized(lock) {
                    if (closed) throw IOException("Video closed")
                    lastOffset = base; lastBytes = result
                }
                result
            } catch (error: Exception) {
                throw IOException("Video read unavailable", error)
            } finally {
                synchronized(lock) { if (pending === read) pending = null }
                buffering?.invoke(false)
            }
        }
        val start = (position - base).toInt()
        val count = minOf(size, bytes.size - start)
        bytes.copyInto(buffer, offset, start, start + count)
        return count
    }
    override fun close() = synchronized(lock) {
        closed = true
        pending?.reply?.completeExceptionally(IOException("Video closed")); pending = null
        waiter?.complete("null"); waiter = null
        lastBytes = ByteArray(0); lastOffset = -1
    }
    companion object { private const val CHUNK = 256L * 1024 }
}
