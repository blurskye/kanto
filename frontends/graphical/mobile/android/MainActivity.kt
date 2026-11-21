package dev.dioxus.main

import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.WebView
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsAnimationCompat
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatDelegate
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewFeature

typealias BuildConfig = bot.kanto.app.BuildConfig

// Metadata helpers are checked independently on the JVM. File bytes are read
// in bounded chunks from an owned descriptor in Rust, never a giant JNI string.
private fun attachmentName(value: String): String = value.substring(
    0, value.offsetByCodePoints(0, minOf(255, value.codePointCount(0, value.length))))
private fun attachmentSize(value: Long?): Long = value?.coerceAtLeast(0) ?: 0

// Latest-point mailbox: one waiter and one replacement, never an event backlog.
internal class DrawerMoves {
    private var token = 0L
    private var latest: String? = null
    private var cancelledToken = 0L
    private var waiter: java.util.concurrent.CompletableFuture<String>? = null
    @Synchronized fun start(value: Long) { finish(); token = value }
    @Synchronized fun next(value: Long): java.util.concurrent.CompletableFuture<String> {
        if (value != 0L && value == cancelledToken) return java.util.concurrent.CompletableFuture.completedFuture("\"cancel\"")
        if (value != token || token == 0L) return java.util.concurrent.CompletableFuture.completedFuture("null")
        latest?.let { latest = null; return java.util.concurrent.CompletableFuture.completedFuture(it) }
        waiter?.complete("null")
        return java.util.concurrent.CompletableFuture<String>().also { waiter = it }
    }
    @Synchronized fun push(point: String): Boolean {
        if (token == 0L) return false
        val pending = waiter
        if (pending != null) { waiter = null; pending.complete(point) } else latest = point
        return true
    }
    @Synchronized fun stop(value: Long) { if (value == token) finish() }
    @Synchronized fun finish(cancelled: Boolean = false) {
        if (cancelled && token != 0L) cancelledToken = token
        token = 0; latest = null
        waiter?.complete(if (cancelled) "\"cancel\"" else "null"); waiter = null
    }
}

/**
 * Kanto paints its own canvas, so no native surface may show through: the
 * window, both system bars and the WebView are pinned to the app canvas. That
 * removes the white flash while the window resizes for the keyboard and the
 * grey strip where the status bar meets the app.
 *
 * The activity theme is `Theme.AppCompat.DayNight.NoActionBar`, because WebView
 * derives `prefers-color-scheme` from the theme's `isLightTheme` attribute: a
 * fixed dark theme would pin the web app to dark no matter what the system
 * says. The canvas follows `uiMode` for the same reason, and the web app - which
 * owns the real appearance preference - repaints the chrome through the
 * native JNI adapter whenever it resolves a theme.
 */
class MainActivity : WryActivity() {
    /** The app answers back itself, so wry must not swallow the gesture. */
    override val handleBackNavigation: Boolean = false
    private var webView: WebView? = null
    private val windowEvents by lazy { WindowEvents(this) }
    // Each native playback owns its listener; the activity has no player policy.
    @androidx.annotation.Keep
    fun audioFocusEvents(): AudioFocusEvents = AudioFocusEvents()
    @androidx.annotation.Keep
    fun startWindowEvents(token: Long): WindowEvents { windowEvents.start(token); return windowEvents }
    @androidx.annotation.Keep
    fun stopWindowEvents(token: Long) { windowEvents.stop(token) }
    private var imeHost: ViewGroup? = null
    @Volatile private var nativeImeResize = false
    @Volatile private var imeBottom = 0
    @Volatile private var imeScrollRequested = false
    private var imeScrollToken = 0L
    @Volatile private var imeScrollActive = false
    @Volatile private var imeNavigationScale = 1.0
    private val darkCanvas = "#0f0f0f"
    // Modern WebView forwards safe-area insets and resizes its visual viewport
    // for the IME. Older engines retain the fitted-window fallback.
    private val edgeToEdge by lazy { (version.substringBefore('.').toIntOrNull() ?: 0) >= 144 }
    private val lightCanvas = "#f7f7f5"
    private var appCanvas: String? = null
    private var video: VideoPlayer? = null
    private var qrScanner: QrScanner? = null
    private var cameraPermissionToken: Long? = null
    private val cameraPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val target = qrScanner?.takeIf { it.token == cameraPermissionToken }
        cameraPermissionToken = null
        if (granted) target?.start() else target?.fail()
    }
    @androidx.annotation.Keep
    fun openQrScanner(token: Long): QrScanner {
        qrScanner?.close()
        return QrScanner(this, token).also {
            qrScanner = it
            if (checkSelfPermission(android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED) it.start()
            else if (cameraPermissionToken != null) it.fail()
            else { cameraPermissionToken = token; cameraPermission.launch(android.Manifest.permission.CAMERA) }
        }
    }
    @androidx.annotation.Keep
    fun closeQrScanner(token: Long) {
        qrScanner?.takeIf { it.token == token }?.close()
    }
    @androidx.annotation.Keep
    fun openVideo(token: Long, descriptor: Int, size: Long, title: String, streaming: Boolean,
        rect: DoubleArray, poster: ByteArray, reducedMotion: Boolean): android.media.MediaDataSource? {
        check(!isDestroyed && !isFinishing)
        video?.dismissImmediately()
        val origin = webView?.let { view ->
            if (rect.size != 4 || rect.any { !it.isFinite() } || rect[2] <= 0 || rect[3] <= 0) return@let null
            val location = IntArray(2)
            view.getLocationOnScreen(location)
            // Mounted rects are CSS viewport pixels (already including UI zoom).
            @Suppress("DEPRECATION") val scale = view.scale.toDouble()
            android.graphics.RectF((location[0] + rect[0] * scale).toFloat(), (location[1] + rect[1] * scale).toFloat(),
                (location[0] + (rect[0] + rect[2]) * scale).toFloat(), (location[1] + (rect[1] + rect[3]) * scale).toFloat())
        }
        android.util.Log.i("KantoMedia", "native open streaming=$streaming bytes=$size")
        video = VideoPlayer(this, token, descriptor, title, if (streaming) VideoSource(size) else null,
            origin, poster, reducedMotion).also { it.show() }
        return video?.source
    }
    @androidx.annotation.Keep
    fun attachVideoFile(token: Long, descriptor: Int) { video?.takeIf { it.token == token }?.attachFile(descriptor) }
    @androidx.annotation.Keep
    fun updateVideoPoster(token: Long, bytes: ByteArray) { video?.takeIf { it.token == token }?.updatePoster(bytes) }
    @androidx.annotation.Keep
    fun failVideo(token: Long) { video?.takeIf { it.token == token }?.fail() }
    @androidx.annotation.Keep
    fun isVideoOpen(token: Long): Boolean = video?.let { it.token == token && it.isShowing } ?: false
    @androidx.annotation.Keep
    fun closeVideo(token: Long) {
        if (video?.token == token) { video?.dismissImmediately(); video = null }
    }

    private val drawerMoves = DrawerMoves()
    private var drawerFingerDown = false

    @androidx.annotation.Keep
    fun startDrawerGesture(token: Long): Boolean {
        if (!drawerFingerDown || isDestroyed) return false
        drawerMoves.start(token)
        return true
    }
    @androidx.annotation.Keep
    fun nextDrawerPoint(token: Long): java.util.concurrent.CompletableFuture<String> = drawerMoves.next(token)
    @androidx.annotation.Keep
    fun stopDrawerGesture(token: Long) { drawerMoves.stop(token) }

    override fun dispatchTouchEvent(event: android.view.MotionEvent): Boolean {
        when (event.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN -> {
                drawerMoves.finish()
                drawerFingerDown = event.pointerCount == 1 && event.getToolType(0) == android.view.MotionEvent.TOOL_TYPE_FINGER
            }
            android.view.MotionEvent.ACTION_POINTER_DOWN, android.view.MotionEvent.ACTION_UP, android.view.MotionEvent.ACTION_CANCEL -> {
                drawerFingerDown = false
                drawerMoves.finish(event.actionMasked != android.view.MotionEvent.ACTION_UP)
            }
            android.view.MotionEvent.ACTION_MOVE -> {
                val view = webView
                if (drawerFingerDown && view != null && event.pointerCount == 1) {
                    val origin = IntArray(2)
                    view.getLocationOnScreen(origin)
                    val density = resources.displayMetrics.density
                    val x = (event.rawX-origin[0])/density
                    val y = (event.rawY-origin[1])/density
                    // Rust has already claimed this drag. Bypass the blocking
                    // WebView pointermove XHR; down/up and unclaimed scrolling
                    // still go through the normal platform event path.
                    if (drawerMoves.push("[$x,$y]")) return true
                }
            }
        }
        return super.dispatchTouchEvent(event)
    }

    override fun onPause() {
        qrScanner?.takeIf { it.isShowing }?.close()
        video?.background()
        drawerFingerDown = false
        drawerMoves.finish(cancelled = true)
        super.onPause()
    }

    // One user-granted selection at a time, with a bounded worker and no storage
    // permission or persistent URI grant. This method is called through JNI.
    @androidx.annotation.Keep
    fun pickAvatarAttachment(mime: String): java.util.concurrent.CompletableFuture<String> {
        val result = pickAttachment(mime)
        if (attachmentResult === result) attachmentAvatar = true
        return result
    }

    private fun avatarProjection(preview: String?): String {
        require(preview != null && preview.startsWith("data:image/png;base64,") && preview.length <= 512 * 1024)
        val bytes = android.util.Base64.decode(preview.substringAfter(','), android.util.Base64.DEFAULT)
        val bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
        android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        require(bounds.outWidth in 1..256 && bounds.outHeight in 1..256)
        val image = requireNotNull(android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size))
        try {
            val output = android.graphics.Bitmap.createBitmap(128, 128, android.graphics.Bitmap.Config.ARGB_8888)
            try {
                val canvas = android.graphics.Canvas(output)
                canvas.drawColor(android.graphics.Color.rgb(238, 238, 238))
                val factor = maxOf(128f / image.width, 128f / image.height)
                val left = (128f - image.width * factor) / 2f
                val top = (128f - image.height * factor) / 2f
                canvas.drawBitmap(image, null, android.graphics.RectF(left, top, 128f - left, 128f - top), android.graphics.Paint(android.graphics.Paint.FILTER_BITMAP_FLAG))
                val jpeg = java.io.ByteArrayOutputStream()
                check(output.compress(android.graphics.Bitmap.CompressFormat.JPEG, 75, jpeg))
                val avatar = "data:image/jpeg;base64," + android.util.Base64.encodeToString(jpeg.toByteArray(), android.util.Base64.NO_WRAP)
                require(avatar.length <= 16 * 1024)
                return avatar
            } finally { output.recycle() }
        } finally { image.recycle() }
    }

    private var attachmentResult: java.util.concurrent.CompletableFuture<String>? = null
    private var attachmentAvatar = false
    private val attachmentReader = java.util.concurrent.Executors.newSingleThreadExecutor()
    private var attachmentCancellation: android.os.CancellationSignal? = null
    private val attachmentPicker = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri -> receiveAttachment(uri) }
    private val mediaPicker = registerForActivityResult(
        ActivityResultContracts.PickVisualMedia()
    ) { uri -> receiveAttachment(uri) }

    private fun receiveAttachment(uri: android.net.Uri?) {
        val result = attachmentResult ?: return
        val avatar = attachmentAvatar
        if (uri == null) {
            result.complete("null")
            attachmentResult = null
            return
        }
        val cancellation = android.os.CancellationSignal()
        attachmentCancellation = cancellation
        attachmentReader.execute {
            try {
                require(uri.scheme == "content")
                var name = "attachment"
                var size = 0L
                contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME, android.provider.OpenableColumns.SIZE), null, null, null, cancellation)?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val nameColumn = cursor.getColumnIndex(android.provider.OpenableColumns.DISPLAY_NAME)
                        if (nameColumn >= 0) name = attachmentName(cursor.getString(nameColumn) ?: name)
                        val sizeColumn = cursor.getColumnIndex(android.provider.OpenableColumns.SIZE)
                        size = attachmentSize(if (sizeColumn >= 0 && !cursor.isNull(sizeColumn)) cursor.getLong(sizeColumn) else null)
                    }
                }
                val type = contentResolver.getType(uri)
                    ?: android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
                    ?: "application/octet-stream"
                val preview = if (Build.VERSION.SDK_INT >= 29 && (type.startsWith("image/") || type.startsWith("video/"))) runCatching {
                    val bitmap = contentResolver.loadThumbnail(uri, android.util.Size(256, 256), cancellation)
                    try {
                        val bytes = java.io.ByteArrayOutputStream()
                        check(bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, bytes))
                        "data:image/png;base64," + android.util.Base64.encodeToString(bytes.toByteArray(), android.util.Base64.NO_WRAP)
                    } finally { bitmap.recycle() }
                }.getOrNull() else null
                // Use the same owned future/worker so Activity destruction
                // settles an avatar conversion too, including queued work.
                // Some document providers have no thumbnail, even for ordinary
                // photos. Decode those at a bounded size. SVG is projected in
                // Rust from the granted descriptor, never loaded into a WebView.
                val projection = if (avatar) runCatching {
                    val pixels = preview ?: if (Build.VERSION.SDK_INT >= 28 && type != "image/svg+xml") {
                        val source = android.graphics.ImageDecoder.createSource(contentResolver, uri)
                        val bitmap = android.graphics.ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                            require(info.size.width > 0 && info.size.height > 0)
                            val factor = minOf(1f, 256f / maxOf(info.size.width, info.size.height))
                            decoder.setTargetSize(maxOf(1, (info.size.width * factor).toInt()), maxOf(1, (info.size.height * factor).toInt()))
                            decoder.allocator = android.graphics.ImageDecoder.ALLOCATOR_SOFTWARE
                        }
                        try {
                            val bytes = java.io.ByteArrayOutputStream()
                            check(bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, bytes))
                            "data:image/png;base64," + android.util.Base64.encodeToString(bytes.toByteArray(), android.util.Base64.NO_WRAP)
                        } finally { bitmap.recycle() }
                    } else null
                    avatarProjection(pixels)
                }.getOrNull() else preview
                cancellation.throwIfCanceled()
                result.complete(org.json.JSONObject()
                    .put("name", name).put("size", size).put("uri", uri.toString())
                    .put("content_type", type).put("preview", projection ?: org.json.JSONObject.NULL)
                    .toString())
            } catch (error: Exception) {
                result.completeExceptionally(error)
            } finally {
                runOnUiThread {
                    if (attachmentResult === result) {
                        attachmentResult = null
                        attachmentCancellation = null
                    }
                }
            }
        }
    }

    @androidx.annotation.Keep
    fun pickAttachment(mime: String): java.util.concurrent.CompletableFuture<String> {
        val result = java.util.concurrent.CompletableFuture<String>()
        if (attachmentResult != null || isDestroyed) {
            result.completeExceptionally(IllegalStateException("File picker unavailable"))
            return result
        }
        attachmentAvatar = false
        attachmentResult = result
        try {
            if (mime == "image/*,video/*") {
                check(ActivityResultContracts.PickVisualMedia.isPhotoPickerAvailable(this)) {
                    "Media picker unavailable on this device. Use Files instead."
                }
                mediaPicker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo))
            } else {
                attachmentPicker.launch(arrayOf(mime))
            }
        } catch (error: Exception) {
            attachmentResult = null
            result.completeExceptionally(error)
        }
        return result
    }

    /** Called off the UI thread. Rust immediately owns and closes the detached
     * descriptor, including when its awaiting component has been disposed. */
    @androidx.annotation.Keep
    fun openAttachmentDescriptor(value: String): Int {
        check(!isDestroyed)
        val uri = android.net.Uri.parse(value)
        require(uri.scheme == "content")
        return contentResolver.openFileDescriptor(uri, "r")?.use { it.detachFd() }
            ?: throw java.io.IOException("Document is unavailable")
    }

    private fun systemDark(): Boolean {
        val mode = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        return mode == Configuration.UI_MODE_NIGHT_YES
    }

    private fun canvasHex(): String = appCanvas ?: when (getSharedPreferences("appearance", MODE_PRIVATE).getString("theme", "system")) {
        "dark" -> darkCanvas
        "light" -> lightCanvas
        else -> if (systemDark()) darkCanvas else lightCanvas
    }

    @androidx.annotation.Keep
    fun rememberTheme(theme: String) {
        require(theme in arrayOf("system", "dark", "light"))
        getSharedPreferences("appearance", MODE_PRIVATE).edit().putString("theme", theme).apply()
    }

    private fun canvas(): Int = Color.parseColor(canvasHex())

    /** Rust resolves the palette; JNI updates native surfaces on the UI thread. */
    @androidx.annotation.Keep
    fun paintChrome(color: String) {
        val parsed = Color.parseColor(color)
        val changed = canvas() != parsed
        appCanvas = color
        webView?.setBackgroundColor(parsed)
        if (changed) dressWindow()
    }

    /**
     * Only safe once the decor view exists, which is after `super.onCreate`.
     * The insets controller is reached through the decor view, and the platform
     * throws (not returns null) when it is missing.
     */
    private fun dressWindow() {
        val color = canvas()
        try {
            window.setBackgroundDrawable(ColorDrawable(color))
            // Resize the WebView with the keyboard instead of panning the window.
            window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
            WindowCompat.setDecorFitsSystemWindows(window, !edgeToEdge)
            window.statusBarColor = if (edgeToEdge) Color.TRANSPARENT else color
            window.navigationBarColor = if (edgeToEdge) Color.TRANSPARENT else color
            if (edgeToEdge && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                val attributes = window.attributes
                attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                window.attributes = attributes
            }
            if (edgeToEdge && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                window.isStatusBarContrastEnforced = false
                window.isNavigationBarContrastEnforced = false
            }
            val dark = isDarkColor(color)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val flags = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                    WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
                // A light canvas takes dark icons and the other way around.
                window.insetsController?.setSystemBarsAppearance(if (dark) 0 else flags, flags)
            } else {
                @Suppress("DEPRECATION")
                var visibility = window.decorView.systemUiVisibility
                val lightFlags =
                    View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
                visibility = if (dark) visibility and lightFlags.inv() else visibility or lightFlags
                window.decorView.systemUiVisibility = visibility
            }
        } catch (error: Exception) {
            Logger.warn("Unable to dress the window: $error")
        }
    }

    private fun isDarkColor(color: Int): Boolean {
        val luminance = (0.299 * Color.red(color) + 0.587 * Color.green(color) + 0.114 * Color.blue(color)) / 255.0
        return luminance < 0.5
    }

    /**
     * The web app owns the navigation stack: every surface that can be popped
     * registers a handler, so back means the same thing it does in a native app
     * (page -> menu -> close -> close the drawer -> leave). The app calls
     * the native task API when nothing claims the press.
     *
     * Registered on the dispatcher rather than `onBackPressed`: from Android 14
     * on, the framework routes back through `OnBackInvokedCallback` and would
     * never call the deprecated method.
     */
    private fun forwardBack() { windowEvents.back() }

    /**
     * The chat composer follows real IME insets through WebView's native root
     * scroll, without waiting for a new Blink layout each frame. The document
     * pins its header/chat viewport. Other surfaces retain the resize fallback.
     */
    private fun synchronizeKeyboard(view: WebView) {
        if (!edgeToEdge || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val host = view.parent as? ViewGroup ?: return
        imeHost = host
        val baseBottom = host.paddingBottom
        var bottom = 0
        var target = 0
        var navigation = 0
        var imeScroll = 0
        // The app is a fitted viewport, never a pannable document. Preparing
        // composer focus can enlarge the HTML root before an IME actually opens;
        // focus reveal and touch must not move that root in the meantime or after
        // dismissal. Only the active IME owns vertical root movement. Inner chat,
        // textarea and settings scroll ports remain browser-owned.
        view.setOnScrollChangeListener { _, x, y, _, _ ->
            val allowedY = if (imeScrollActive) imeScroll else 0
            if (x != 0 || y != allowedY) view.scrollTo(0, allowedY)
        }
        val animations = mutableSetOf<WindowInsetsAnimationCompat>()
        val ime = WindowInsetsCompat.Type.ime()
        val bottomTypes = intArrayOf(WindowInsetsCompat.Type.navigationBars(), WindowInsetsCompat.Type.displayCutout())
        fun isIme(animation: WindowInsetsAnimationCompat) = animation.typeMask and ime != 0
        fun resize(value: Int) {
            bottom = value.coerceAtLeast(0)
            imeBottom = bottom
            if (imeScrollActive) {
                // CSS zoom scales the retained safe-area padding too.
                imeScroll = (bottom - Math.round(navigation * imeNavigationScale).toInt()).coerceAtLeast(0)
                view.scrollTo(0, imeScroll)
                return
            }
            val padding = baseBottom + bottom
            if (host.paddingBottom != padding) {
                host.setPadding(host.paddingLeft, host.paddingTop, host.paddingRight, padding)
            }
        }
        fun remaining(insets: WindowInsetsCompat): WindowInsetsCompat {
            val builder = WindowInsetsCompat.Builder(insets).setInsets(ime, Insets.NONE)
            // Near the end of dismissal, keep only the navigation/cutout area
            // still overlapping the resized WebView. Never apply it twice.
            for (type in bottomTypes) {
                val area = insets.getInsets(type)
                builder.setInsets(type, Insets.of(area.left, area.top, area.right, if (imeScrollActive) area.bottom else (area.bottom - bottom).coerceAtLeast(0)))
            }
            return builder.build()
        }
        fun finishScroll() {
            if (bottom != 0 || !imeScrollActive) return
            imeScroll = 0
            view.scrollTo(0, 0)
            imeScrollActive = false
            imeScrollRequested = false
            windowEvents.imeEnded()
        }
        ViewCompat.setOnApplyWindowInsetsListener(host) { _, insets ->
            navigation = insets.getInsets(WindowInsetsCompat.Type.navigationBars()).bottom
            target = insets.getInsets(ime).bottom
            // onPrepare precedes the endpoint layout. Instant changes (including
            // disabled system animations) must also select and settle the mode.
            if (animations.isEmpty()) {
                if (bottom == 0 && target > 0) imeScrollActive = imeScrollRequested
                resize(target)
                finishScroll()
                windowEvents.publish()
            }
            remaining(insets)
        }
        ViewCompat.setWindowInsetsAnimationCallback(host, object : WindowInsetsAnimationCompat.Callback(WindowInsetsAnimationCompat.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
            override fun onPrepare(animation: WindowInsetsAnimationCompat) {
                if (isIme(animation)) {
                    if (animations.isEmpty() && bottom == 0) imeScrollActive = imeScrollRequested
                    animations.add(animation)
                }
            }
            override fun onProgress(insets: WindowInsetsCompat, runningAnimations: MutableList<WindowInsetsAnimationCompat>): WindowInsetsCompat {
                val moving = runningAnimations.any { isIme(it) }
                if (moving) resize(insets.getInsets(ime).bottom)
                val forwarded = remaining(insets)
                // WebView's CSS safe areas are updated by apply-insets, not
                // by an animation callback. No evaluateJavascript per frame.
                if (moving) ViewCompat.dispatchApplyWindowInsets(view, forwarded)
                return forwarded
            }
            override fun onEnd(animation: WindowInsetsAnimationCompat) {
                if (animations.remove(animation) && animations.isEmpty()) {
                    resize(target)
                    finishScroll()
                    windowEvents.publish()
                    ViewCompat.requestApplyInsets(host)
                }
            }
        })
        nativeImeResize = true
        ViewCompat.requestApplyInsets(host)
    }

    override fun onDestroy() {
        qrScanner?.close()
        qrScanner = null
        windowEvents.close()
        video?.dismissImmediately()
        video = null
        drawerMoves.finish()
        attachmentCancellation?.cancel()
        attachmentResult?.complete("null")
        attachmentResult = null
        attachmentReader.shutdownNow()
        imeHost?.let {
            ViewCompat.setWindowInsetsAnimationCallback(it, null)
            ViewCompat.setOnApplyWindowInsetsListener(it, null)
        }
        imeHost = null
        webView?.setOnScrollChangeListener(null)
        nativeImeResize = false
        imeScrollActive = false
        imeScrollRequested = false
        imeBottom = 0
        webView = null
        super.onDestroy()
    }

    /** Called by Rust before composer focus; only this scope may cancel it. */
    @androidx.annotation.Keep
    fun prepareImeScroll(token: Long, scale: Double): Boolean {
        if (!nativeImeResize || !scale.isFinite() || scale !in 0.5..3.0
            || (imeBottom != 0 && !imeScrollActive)) return false
        imeScrollToken = token
        imeNavigationScale = scale
        imeScrollRequested = true
        return true
    }
    @androidx.annotation.Keep
    fun cancelImeScroll(token: Long) {
        if (token != imeScrollToken) return
        imeScrollToken = 0
        imeScrollRequested = false
        if (imeScrollActive) {
            imeScrollActive = false
            webView?.scrollTo(0, 0)
            imeHost?.let { ViewCompat.requestApplyInsets(it) }
        }
    }
    @androidx.annotation.Keep
    fun cancelImeScrollIfHidden(token: Long): Boolean {
        if (token != imeScrollToken || imeBottom != 0) return false
        cancelImeScroll(token)
        return true
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        // The web app decides light or dark; DayNight only supplies the system
        // signal that WebView turns into `prefers-color-scheme`.
        AppCompatDelegate.setDefaultNightMode(AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM)
        super.onCreate(savedInstanceState)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = forwardBack()
        })
        dressWindow()
    }

    override fun onResume() {
        super.onResume()
        video?.foreground()
        dressWindow()
    }

    /** `uiMode` is handled in place, so the WebView keeps its state. */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Preserve explicit palettes while Rust resolves a System preference.
        windowEvents.publish()
        dressWindow()
    }

    override fun onWebViewCreate(webView: WebView) {
        this.webView = webView
        windowEvents.attach(webView)
        webView.isVerticalScrollBarEnabled = false
        webView.isHorizontalScrollBarEnabled = false
        WebView.setWebContentsDebuggingEnabled(BuildConfig.DEBUG)
        // The WebView is white until a page paints over it, which is exactly the
        // flash seen while the keyboard resizes the window.
        webView.setBackgroundColor(canvas())
        // Kanto ships its own palettes; algorithmic darkening would fight them.
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
            WebSettingsCompat.setAlgorithmicDarkeningAllowed(webView.settings, false)
        }
        // Wry calls this hook before setContentView; wait for its real parent.
        if (webView.isAttachedToWindow) {
            synchronizeKeyboard(webView)
        } else {
            webView.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
                override fun onViewAttachedToWindow(view: View) {
                    view.removeOnAttachStateChangeListener(this)
                    synchronizeKeyboard(webView)
                }
                override fun onViewDetachedFromWindow(view: View) = Unit
            })
        }
    }
}
