package dev.dioxus.main

import android.app.Activity
import android.app.Dialog
import android.graphics.Color
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.*
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.view.*
import android.widget.Button
import android.widget.FrameLayout
import android.widget.TextView
import androidx.annotation.Keep
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CompletableFuture

/** Native acquisition only: raw luminance is decoded in Rust, never persisted. */
@Keep
class QrScanner(private val activity: Activity, val token: Long) : Dialog(activity, android.R.style.Theme_Material_NoActionBar) {
    private val ui = Handler(Looper.getMainLooper())
    private val thread = HandlerThread("KantoQrCamera").also { it.start() }
    private val worker = Handler(thread.looper)
    @Volatile private var closed = false
    @Volatile private var opening = false
    private var cleanupDone = false
    private var failure: Exception? = null
    private var waiter: CompletableFuture<ByteArray>? = null
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var reader: ImageReader? = null
    private var surface: Surface? = null
    private var lastFrame = 0L
    private val timeout = Runnable { fail() }

    @Synchronized @Keep fun next(): CompletableFuture<ByteArray> {
        failure?.let { return CompletableFuture<ByteArray>().also { value -> value.completeExceptionally(it) } }
        if (closed) return CompletableFuture.completedFuture(ByteArray(0))
        check(waiter == null)
        return CompletableFuture<ByteArray>().also { waiter = it }
    }
    @Synchronized private fun deliver(frame: ByteArray) {
        waiter?.complete(frame)
        waiter = null
    }
    @Synchronized private fun wanted(): Boolean = !closed && waiter != null
    @Synchronized fun fail() {
        failure = java.io.IOException("Camera unavailable")
        waiter?.completeExceptionally(failure!!)
        waiter = null
        close()
    }
    @Synchronized fun close() {
        if (closed) return
        closed = true
        deliver(ByteArray(0))
        ui.removeCallbacks(timeout)
        worker.post {
            session?.close(); session = null
            camera?.close(); camera = null
            reader?.close(); reader = null
            surface?.release(); surface = null
            cleanupDone = true
            // Keep the callback looper alive until an in-flight open supplies
            // its CameraDevice, so a late device can still be closed.
            if (!opening) thread.quitSafely()
        }
        ui.post { if (isShowing) dismiss() }
    }
    private fun finishedOpen() {
        opening = false
        if (closed && cleanupDone) thread.quitSafely()
    }
    fun start() {
        if (closed || isShowing) return
        val root = FrameLayout(activity).apply { setBackgroundColor(Color.BLACK) }
        val preview = TextureView(activity)
        root.addView(preview, FrameLayout.LayoutParams(-1, -1))
        val dp = activity.resources.displayMetrics.density
        val hint = TextView(activity).apply {
            text = "Point the camera at the ticket QR code"
            setTextColor(Color.WHITE); textSize = 16f; gravity = Gravity.CENTER
            setPadding((16 * dp).toInt(), 0, (16 * dp).toInt(), 0)
        }
        root.addView(hint, FrameLayout.LayoutParams(-1, (64 * dp).toInt(), Gravity.TOP))
        val cancel = Button(activity).apply { text = "Cancel scan"; setOnClickListener { close() } }
        root.addView(cancel, FrameLayout.LayoutParams(-1, (56 * dp).toInt(), Gravity.BOTTOM))
        setContentView(root)
        setOnDismissListener { close() }
        preview.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) = open(preview, texture)
            override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) { close() }
            override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean { close(); return true }
            override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
        }
        show()
        window?.setLayout(-1, -1)
        ui.postDelayed(timeout, 15000)
    }
    @Suppress("MissingPermission", "DEPRECATION")
    private fun open(preview: TextureView, texture: SurfaceTexture) {
        if (closed) return
        try {
            val manager = activity.getSystemService(android.content.Context.CAMERA_SERVICE) as CameraManager
            val id = manager.cameraIdList.firstOrNull { manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK }
                ?: manager.cameraIdList.firstOrNull() ?: return fail()
            val info = manager.getCameraCharacteristics(id)
            val formats = info.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) ?: return fail()
            val previews = formats.getOutputSizes(SurfaceTexture::class.java).toSet()
            val size = formats.getOutputSizes(ImageFormat.YUV_420_888)
                .filter { it in previews && it.width.toLong() * it.height <= 1920 * 1080 }
                .maxByOrNull { it.width.toLong() * it.height } ?: return fail()
            texture.setDefaultBufferSize(size.width, size.height)
            val rotation = (info.get(CameraCharacteristics.SENSOR_ORIENTATION)!! - activity.windowManager.defaultDisplay.rotation * 90 + 360) % 360
            val rotatedWidth = if (rotation % 180 == 0) size.width else size.height
            val rotatedHeight = if (rotation % 180 == 0) size.height else size.width
            val scale = minOf(preview.width.toFloat() / rotatedWidth, preview.height.toFloat() / rotatedHeight)
            preview.setTransform(Matrix().apply {
                postTranslate(-preview.width / 2f, -preview.height / 2f)
                postScale(size.width.toFloat() / preview.width, size.height.toFloat() / preview.height)
                postRotate(rotation.toFloat())
                postScale(scale, scale)
                postTranslate(preview.width / 2f, preview.height / 2f)
            })
            surface = Surface(texture)
            reader = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 2).also { source ->
                source.setOnImageAvailableListener({ images ->
                    try {
                        images.acquireLatestImage()?.use { image ->
                            ui.removeCallbacks(timeout)
                            val now = android.os.SystemClock.elapsedRealtime()
                            if (!wanted() || now - lastFrame < 120) return@use
                            lastFrame = now
                            val crop = image.cropRect
                            val plane = image.planes[0]
                            val buffer = plane.buffer
                            val frame = ByteBuffer.allocate(8 + crop.width() * crop.height()).order(ByteOrder.LITTLE_ENDIAN)
                            frame.putInt(crop.width()).putInt(crop.height())
                            val base = buffer.position()
                            for (y in crop.top until crop.bottom) for (x in crop.left until crop.right) {
                                frame.put(buffer.get(base + y * plane.rowStride + x * plane.pixelStride))
                            }
                            deliver(frame.array())
                        }
                    } catch (_: Exception) { fail() }
                }, worker)
            }
            opening = true
            manager.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(device: CameraDevice) {
                    if (closed) { device.close(); finishedOpen(); return }
                    camera = device
                    finishedOpen()
                    try {
                        val targets = listOf(surface!!, reader!!.surface)
                        device.createCaptureSession(targets, object : CameraCaptureSession.StateCallback() {
                            override fun onConfigured(value: CameraCaptureSession) {
                                if (closed) { value.close(); return }
                                session = value
                                try {
                                    val request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                                        targets.forEach { addTarget(it) }
                                        set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                                    }.build()
                                    value.setRepeatingRequest(request, null, worker)
                                } catch (_: Exception) { fail() }
                            }
                            override fun onConfigureFailed(value: CameraCaptureSession) { value.close(); fail() }
                        }, worker)
                    } catch (_: Exception) { fail() }
                }
                override fun onDisconnected(device: CameraDevice) { device.close(); finishedOpen(); fail() }
                override fun onError(device: CameraDevice, error: Int) { device.close(); finishedOpen(); fail() }
            }, worker)
        } catch (_: Exception) { worker.post { finishedOpen(); fail() } }
    }
}
