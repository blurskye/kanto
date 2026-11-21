package dev.dioxus.main

import android.app.Dialog
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.BitmapFactory
import android.graphics.RectF
import android.graphics.SurfaceTexture
import android.graphics.drawable.ColorDrawable
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.ColorFilter
import android.graphics.PixelFormat
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.text.TextUtils
import android.view.Gravity
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.TextView
import androidx.core.graphics.PathParser
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

/** OS decoder and controls only. Rust owns bytes, authorization and preview lifetime. */
internal class VideoPlayer(context: Context, val token: Long, fd: Int, title: String, val source: VideoSource? = null,
    origin: RectF? = null, posterBytes: ByteArray = byteArrayOf(), reducedMotion: Boolean = false) :
    Dialog(context, android.R.style.Theme_Material_NoActionBar), TextureView.SurfaceTextureListener {
    private val handler = Handler(Looper.getMainLooper())
    private val player = MediaPlayer()
    private var descriptor = if (fd >= 0) ParcelFileDescriptor.fromFd(fd) else null
    private val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val attributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build()
    private val focusListener = AudioManager.OnAudioFocusChangeListener { if (it < 0) pause() }
    private val focus = if (android.os.Build.VERSION.SDK_INT >= 26) AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(attributes).setOnAudioFocusChangeListener(focusListener).build() else null
    private var active = true
    private var ready = false
    private var released = false
    private var closing = false
    private var videoSurface: Surface? = null
    private lateinit var motion: VideoMotion
    private var preparing = false
    private var rendered = false
    private var dragging = false
    private var resumeAfterSeek = false
    private var muted = false
    private lateinit var header: LinearLayout
    private lateinit var controls: LinearLayout
    private val accessibility = context.getSystemService(Context.ACCESSIBILITY_SERVICE) as android.view.accessibility.AccessibilityManager
    private val hideControls = Runnable { if (ready && player.isPlaying && !dragging) showControls(false) }
    private var controlsVisible = true
    private var videoWidth = 0
    private var videoHeight = 0
    private val root = FrameLayout(context).apply { clipChildren = false; clipToPadding = false }
    private val poster = ImageView(context).apply {
        scaleType = ImageView.ScaleType.FIT_CENTER
        // Only the bounded thumbnail crosses the bridge, never video bytes.
        if (posterBytes.size <= 512 * 1024) {
            val options = BitmapFactory.Options().apply { inJustDecodeBounds = true; inSampleSize = 1 }
            BitmapFactory.decodeByteArray(posterBytes, 0, posterBytes.size, options)
            if (options.outWidth > 0 && options.outHeight > 0) {
                while (options.outWidth / options.inSampleSize > 512 || options.outHeight / options.inSampleSize > 512) options.inSampleSize *= 2
                options.inJustDecodeBounds = false
                BitmapFactory.decodeByteArray(posterBytes, 0, posterBytes.size, options)?.let {
                    videoWidth = it.width; videoHeight = it.height; setImageBitmap(it)
                }
            }
        }
    }
    private val surface = TextureView(context).apply { isOpaque = false }
    private val media = object : FrameLayout(context) {
        override fun onMeasure(w: Int, h: Int) {
            val availableWidth = View.MeasureSpec.getSize(w)
            val availableHeight = View.MeasureSpec.getSize(h)
            val width = if (videoWidth > 0) videoWidth else 16
            val height = if (videoHeight > 0) videoHeight else 9
            val ratio = minOf(availableWidth.toDouble() / width, availableHeight.toDouble() / height)
            super.onMeasure(View.MeasureSpec.makeMeasureSpec((width * ratio).toInt(), View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec((height * ratio).toInt(), View.MeasureSpec.EXACTLY))
        }
    }
    private val status = text("", 15).apply { gravity = Gravity.CENTER; visibility = View.GONE }
    private val spinner = android.widget.ProgressBar(context).apply {
        contentDescription = "Loading video"
        indeterminateTintList = ColorStateList.valueOf(Color.WHITE)
    }
    private val showSpinner = Runnable { if (!released && status.visibility != View.VISIBLE) spinner.visibility = View.VISIBLE }
    private val elapsed = text("0:00", 12)
    private val duration = text("–:––", 12)
    private val seek = SeekBar(context).apply {
        contentDescription = "Video position"
        progressTintList = ColorStateList.valueOf(Color.WHITE)
        progressBackgroundTintList = ColorStateList.valueOf(0xff555558.toInt())
        thumbTintList = ColorStateList.valueOf(Color.WHITE)
        splitTrack = false
        isEnabled = false
    }
    private val toggle = button("Play", "play", 64) { if (player.isPlaying) pause() else play() }
    private val mute = button("Mute", "volume") {
        muted = !muted
        player.setVolume(if (muted) 0f else 1f, if (muted) 0f else 1f)
        muteState()
    }
    private val rewind = button("Back 10 seconds", "back") { jump(-10000) }
    private val forward = button("Forward 10 seconds", "forward") { jump(10000) }
    private val tick = object : Runnable {
        override fun run() {
            if (released) return
            if (ready && !dragging) {
                seek.progress = player.currentPosition
                val stamp = time(player.currentPosition)
                if (elapsed.text.toString() != stamp) elapsed.text = stamp
            }
            handler.postDelayed(this, 250)
        }
    }

    init {
        setContentView(root)
        root.isFocusableInTouchMode = true
        root.contentDescription = "Video controls"
        root.setOnClickListener { showControls(!controlsVisible) }
        setCanceledOnTouchOutside(false)
        window?.let {
            // The single native flight owns presentation; no default window
            // animation, opaque decor or WebView poster may animate underneath.
            it.setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
            it.setFormat(PixelFormat.TRANSLUCENT)
            it.setWindowAnimations(0)
            it.clearFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND)
            WindowCompat.setDecorFitsSystemWindows(it, false)
            WindowCompat.getInsetsController(it, root).apply {
                isAppearanceLightStatusBars = false
                isAppearanceLightNavigationBars = false
            }
            it.statusBarColor = Color.TRANSPARENT
            it.navigationBarColor = Color.TRANSPARENT
            it.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN)
        }
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val safe = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
            insets
        }
        root.addView(media, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        media.addView(surface, FrameLayout.LayoutParams(-1, -1))
        media.addView(poster, FrameLayout.LayoutParams(-1, -1))
        surface.surfaceTextureListener = this
        root.addView(status, FrameLayout.LayoutParams(-1, dp(72), Gravity.CENTER))
        root.addView(spinner, FrameLayout.LayoutParams(dp(36), dp(36), Gravity.CENTER))
        source?.buffering = { loading -> handler.post {
            if (!released) {
                handler.removeCallbacks(showSpinner)
                if (loading) handler.postDelayed(showSpinner, 200)
                else if (ready) spinner.visibility = View.GONE
            }
        } }
        header = LinearLayout(context).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(20), dp(8), dp(12), dp(8))
            setBackgroundColor(0xe60c0c0e.toInt())
        }
        val labels = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        labels.addView(text("Video", 15).apply { setTypeface(typeface, android.graphics.Typeface.BOLD) })
        labels.addView(text(title, 12).apply {
            setTextColor(0xffb6b6bc.toInt()); maxLines = 1; ellipsize = TextUtils.TruncateAt.END
        })
        header.addView(labels, LinearLayout.LayoutParams(0, -2, 1f))
        header.addView(mute)
        val close = button("Close video", "close") { dismiss() }
        header.addView(close)
        root.addView(header, FrameLayout.LayoutParams(-1, dp(72), Gravity.TOP))
        controls = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(10))
            background = rounded(0xf0222226.toInt(), 24)
        }
        val times = LinearLayout(context)
        times.addView(elapsed, LinearLayout.LayoutParams(0, -2, 1f))
        times.addView(duration)
        controls.addView(times)
        controls.addView(seek, LinearLayout.LayoutParams(-1, dp(44)))
        val transport = LinearLayout(context).apply { gravity = Gravity.CENTER; isBaselineAligned = false }
        transport.addView(rewind)
        transport.addView(toggle, LinearLayout.LayoutParams(dp(64), dp(64)).apply { setMargins(dp(24), 0, dp(24), 0) })
        transport.addView(forward)
        controls.addView(transport)
        root.addView(controls, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM).apply { setMargins(dp(16), 0, dp(16), dp(16)) })
        setControls(false)
        seek.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onStartTrackingTouch(bar: SeekBar) {
                dragging = true; resumeAfterSeek = player.isPlaying; pause(); showControls(true)
            }
            override fun onProgressChanged(bar: SeekBar, position: Int, fromUser: Boolean) {
                if (fromUser) elapsed.text = time(position)
            }
            override fun onStopTrackingTouch(bar: SeekBar) {
                dragging = false
                if (ready) seekTo(bar.progress.toLong())
                if (resumeAfterSeek) play()
            }
        })
        player.setAudioAttributes(attributes)
        player.setOnPreparedListener {
            if (released || closing) return@setOnPreparedListener
            ready = true; preparing = false
            videoWidth = it.videoWidth; videoHeight = it.videoHeight; media.requestLayout()
            seek.max = it.duration.coerceAtLeast(1); duration.text = time(it.duration)
            status.visibility = View.GONE; spinner.visibility = View.GONE; setControls(true)
            android.util.Log.i("KantoMedia", "native ready duration=${it.duration}")
            play(); handler.post(tick)
        }
        player.setOnInfoListener { _, what, _ ->
            if (released || closing) return@setOnInfoListener false
            if (what == MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START) {
                rendered = true
                android.util.Log.i("KantoMedia", "native first-frame")
            }
            if (what == MediaPlayer.MEDIA_INFO_BUFFERING_START) spinner.visibility = View.VISIBLE
            if (what == MediaPlayer.MEDIA_INFO_BUFFERING_END || what == MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START) spinner.visibility = View.GONE
            false
        }
        player.setOnVideoSizeChangedListener { _, w, h ->
            if (!released && !closing) { videoWidth = w; videoHeight = h; media.requestLayout() }
        }
        player.setOnSeekCompleteListener { android.util.Log.i("KantoMedia", "native seeked position=${it.currentPosition}") }
        player.setOnCompletionListener { pause(); seek.progress = seek.max; elapsed.text = time(it.duration) }
        player.setOnErrorListener { _, what, extra ->
            android.util.Log.w("KantoMedia", "native error code=$what detail=$extra")
            fail(); true
        }
        setOnDismissListener {
            if (!released) {
                released = true; ready = false
                handler.removeCallbacksAndMessages(null)
                motion.stop()
                surface.surfaceTextureListener = null
                // Unblock readAt before release waits for the decoder thread.
                source?.close(); player.release(); videoSurface?.release(); videoSurface = null
                descriptor?.close(); descriptor = null
                poster.setImageDrawable(null)
                if (android.os.Build.VERSION.SDK_INT >= 26 && focus != null) audio.abandonAudioFocusRequest(focus)
                else { @Suppress("DEPRECATION") audio.abandonAudioFocus(focusListener) }
                window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                android.util.Log.i("KantoMedia", "native closed")
            }
        }
        motion = VideoMotion(root, media, listOf(header, controls, spinner, status), origin, reducedMotion)
        setOnShowListener {
            window?.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
            close.requestFocus()
            ViewCompat.requestApplyInsets(root)
            motion.open()
        }
    }

    override fun dismiss() {
        if (released || closing) return
        closing = true
        // Cancel decoder I/O before pause/teardown can wait on it. Retain the
        // last texture through the return flight; no frozen screenshot layer.
        source?.close(); pause()
        motion.close { dismissImmediately() }
    }

    /** Rust retirement, replacement and Activity destruction must not linger. */
    fun dismissImmediately() {
        if (released) return
        closing = true
        source?.close(); motion.stop()
        super.dismiss()
    }

    private fun prepare() {
        if (released || closing || videoSurface == null) return
        try {
            player.setSurface(videoSurface)
            if (preparing || ready || (descriptor == null && source == null)) return
            preparing = true
            if (source != null) player.setDataSource(source)
            else player.setDataSource(checkNotNull(descriptor).fileDescriptor)
            player.prepareAsync()
        } catch (_: Exception) { fail() }
    }
    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        videoSurface = Surface(texture); prepare()
    }
    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = Unit
    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {
        // Swap in-place only once decoded pixels actually reached this texture.
        if (rendered && !closing && !released) poster.visibility = View.GONE
    }
    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        if (!released) { pause(); player.setSurface(null) }
        videoSurface?.release(); videoSurface = null
        return true
    }
    fun updatePoster(bytes: ByteArray) {
        if (released || closing || rendered || bytes.size > 2 * 1024 * 1024) return
        // Optional authenticated projection; decoding cannot block entry, decoder
        // reads, gestures, or the main thread. There is one upgrade per session.
        kotlin.concurrent.thread(name = "KantoPoster", isDaemon = true) {
            val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
            if (options.outWidth !in 1..1920 || options.outHeight !in 1..1920) return@thread
            options.inJustDecodeBounds = false
            val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options) ?: return@thread
            handler.post {
                if (released || closing || rendered) { bitmap.recycle(); return@post }
                poster.setImageBitmap(bitmap)
                if (!ready) { videoWidth = bitmap.width; videoHeight = bitmap.height; media.requestLayout() }
                android.util.Log.i("KantoMedia", "native expanded-poster ${bitmap.width}x${bitmap.height}")
            }
        }
    }
    fun attachFile(fd: Int) {
        if (released || closing) return
        descriptor?.close()
        descriptor = ParcelFileDescriptor.fromFd(fd)
        prepare()
    }
    private fun scheduleHide() {
        handler.removeCallbacks(hideControls)
        if (ready && player.isPlaying && !dragging && !accessibility.isTouchExplorationEnabled
            && context.resources.configuration.keyboard == android.content.res.Configuration.KEYBOARD_NOKEYS) {
            handler.postDelayed(hideControls, 3000)
        }
    }
    private fun showControls(visible: Boolean) {
        if (released || !::header.isInitialized || !::controls.isInitialized) return
        handler.removeCallbacks(hideControls)
        if (!visible && (!ready || dragging || accessibility.isTouchExplorationEnabled)) return
        controlsVisible = visible
        header.visibility = if (visible) View.VISIBLE else View.INVISIBLE
        controls.visibility = if (visible) View.VISIBLE else View.INVISIBLE
        root.contentDescription = if (visible) "Video controls" else "Show video controls"
        if (!visible) root.requestFocus()
        if (visible) scheduleHide()
    }
    override fun onKeyDown(keyCode: Int, event: android.view.KeyEvent): Boolean {
        showControls(true)
        if (keyCode == android.view.KeyEvent.KEYCODE_SPACE || keyCode == android.view.KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE) {
            if (ready) toggle.performClick()
            return true
        }
        return super.onKeyDown(keyCode, event)
    }
    fun background() { active = false; pause() }
    fun foreground() { active = true }
    fun pause() {
        if (!ready || released) return
        val position = try { player.pause(); player.currentPosition } catch (_: IllegalStateException) { return }
        toggle.contentDescription = "Play"; toggle.setImageDrawable(Glyph("play"))
        showControls(true)
        window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        android.util.Log.i("KantoMedia", "native paused position=$position")
    }
    private fun play() {
        if (!ready || released || closing || !active) return
        val granted = if (android.os.Build.VERSION.SDK_INT >= 26 && focus != null) audio.requestAudioFocus(focus)
            else { @Suppress("DEPRECATION") audio.requestAudioFocus(focusListener, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN) }
        if (granted != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return
        player.start(); toggle.contentDescription = "Pause"; toggle.setImageDrawable(Glyph("pause"))
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        android.util.Log.i("KantoMedia", "native playing position=${player.currentPosition}")
        scheduleHide()
    }
    private fun jump(delta: Int) {
        if (ready) seekTo((player.currentPosition.toLong() + delta).coerceIn(0, player.duration.toLong()))
    }
    private fun seekTo(position: Long) {
        if (android.os.Build.VERSION.SDK_INT >= 26) player.seekTo(position, MediaPlayer.SEEK_CLOSEST)
        else { @Suppress("DEPRECATION") player.seekTo(position.toInt()) }
    }
    fun fail() {
        if (released || closing) return
        ready = false; preparing = false
        source?.close()
        handler.removeCallbacks(tick); handler.removeCallbacks(showSpinner)
        spinner.visibility = View.GONE
        window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        showControls(true)
        setControls(false); status.visibility = View.VISIBLE
        status.text = "This video couldn’t be played on this device."
        status.announceForAccessibility(status.text)
    }
    private fun setControls(enabled: Boolean) {
        for (view in arrayOf(seek, toggle, rewind, forward, mute)) { view.isEnabled = enabled; view.alpha = if (enabled) 1f else 0.35f }
    }
    private fun muteState() {
        mute.contentDescription = if (muted) "Unmute" else "Mute"
        mute.setImageDrawable(Glyph(if (muted) "muted" else "volume"))
    }
    private fun dp(value: Int) = (value * context.resources.displayMetrics.density).toInt()
    private fun text(value: String, size: Int) = TextView(context).apply {
        text = value; textSize = size.toFloat(); setTextColor(0xffeeeeef.toInt())
        fontFeatureSettings = "tnum"; includeFontPadding = false
    }
    private fun rounded(color: Int, radius: Int) = GradientDrawable().apply { setColor(color); cornerRadius = dp(radius).toFloat() }
    private fun button(label: String, icon: String, size: Int = 48, action: () -> Unit) = ImageButton(context).apply {
        contentDescription = label; setImageDrawable(Glyph(icon)); setPadding(dp(12), dp(12), dp(12), dp(12))
        layoutParams = LinearLayout.LayoutParams(dp(size), dp(size))
        background = RippleDrawable(ColorStateList.valueOf(0x44ffffff), rounded(if (size == 64) 0xffeeeeef.toInt() else Color.TRANSPARENT, size / 2), rounded(Color.WHITE, size / 2))
        setColorFilter(if (size == 64) 0xff161618.toInt() else Color.WHITE, android.graphics.PorterDuff.Mode.SRC_IN)
        setOnClickListener { action(); if (!released) scheduleHide() }
    }
    private fun time(ms: Int): String {
        val seconds = ms.coerceAtLeast(0) / 1000
        return if (seconds >= 3600) "%d:%02d:%02d".format(seconds / 3600, seconds / 60 % 60, seconds % 60)
        else "%d:%02d".format(seconds / 60, seconds % 60)
    }
}

/** Same 24-unit, rounded-stroke vocabulary as the shared app icons. */
private class Glyph(private val name: String) : Drawable() {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = 1.8f
        strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
    }
    override fun draw(canvas: Canvas) {
        val paths = when (name) {
            "close" -> "M6,6 L18,18 M18,6 L6,18"
            "play" -> "M8,5 L19,12 L8,19 Z"
            "pause" -> "M8,5 L8,19 M16,5 L16,19"
            "volume" -> "M11,5 L6,9 L3,9 L3,15 L6,15 L11,19 Z M15,8 Q19,12 15,16 M18,5 Q25,12 18,19"
            "muted" -> "M11,5 L6,9 L3,9 L3,15 L6,15 L11,19 Z M16,9 L22,15 M22,9 L16,15"
            "back" -> "M8,2 L4,6 L8,10 M4,6 L13,6 A8,8 0,1 1,5,15"
            else -> "M16,2 L20,6 L16,10 M20,6 L11,6 A8,8 0,1 0,19,15"
        }
        canvas.save(); canvas.translate(bounds.left.toFloat(), bounds.top.toFloat())
        canvas.scale(bounds.width() / 24f, bounds.height() / 24f)
        PathParser.createPathFromPathData(paths)?.let { canvas.drawPath(it, paint) }
        if (name == "back" || name == "forward") {
            paint.style = Paint.Style.FILL; paint.textSize = 7f; paint.textAlign = Paint.Align.CENTER
            canvas.drawText("10", 12f, 16f, paint); paint.style = Paint.Style.STROKE
        }
        canvas.restore()
    }
    override fun setAlpha(alpha: Int) { paint.alpha = alpha }
    override fun setColorFilter(filter: ColorFilter?) { paint.colorFilter = filter }
    @Deprecated("Required Drawable API") override fun getOpacity() = PixelFormat.TRANSLUCENT
}
