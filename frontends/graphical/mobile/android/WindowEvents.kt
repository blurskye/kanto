package dev.dioxus.main

import android.app.Activity
import android.content.res.Configuration
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.webkit.WebView
import androidx.annotation.Keep
import org.json.JSONObject

/** Platform facts only. Rust owns theme, navigation, layout and scroll policy. */
@Keep
class WindowEvents(private val activity: Activity) {
    private val values = DrawerMoves()
    private val handler = Handler(Looper.getMainLooper())
    private var view: WebView? = null
    private var back = 0L
    private var imeEnd = 0L
    private val motion = object : ContentObserver(handler) {
        override fun onChange(selfChange: Boolean) { publish() }
    }
    private val settled = Runnable { publish() }
    private val layout = android.view.View.OnLayoutChangeListener { _, left, _, right, _, oldLeft, _, oldRight, _ ->
        // Breakpoints/rotation are immediate; Rust receives settled heights,
        // not every frame of the native resize fallback's IME animation.
        handler.removeCallbacks(settled)
        if (right - left != oldRight - oldLeft) publish()
        else handler.postDelayed(settled, 120)
    }

    fun attach(webView: WebView) {
        view?.removeOnLayoutChangeListener(layout)
        activity.contentResolver.unregisterContentObserver(motion)
        view = webView
        webView.addOnLayoutChangeListener(layout)
        activity.contentResolver.registerContentObserver(
            Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE), false, motion)
    }
    @Keep fun start(token: Long) { back = 0; imeEnd = 0; values.start(token); publish() }
    @Keep fun next(token: Long): java.util.concurrent.CompletableFuture<String> = values.next(token)
    @Keep fun stop(token: Long) { values.stop(token) }
    fun back() { back++; publish() }
    fun imeEnded() { imeEnd++; publish() }
    fun publish() {
        handler.removeCallbacks(settled)
        val density = activity.resources.displayMetrics.density.toDouble()
        values.push(JSONObject()
            .put("dark", (activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES)
            .put("motion", Settings.Global.getFloat(activity.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f)
            .put("back", back).put("ime_end", imeEnd)
            .put("width", Math.round((view?.width ?: 0) / density))
            .put("height", Math.round(((view?.height ?: 0) - (view?.scrollY ?: 0)) / density))
            .toString())
    }
    fun close() {
        handler.removeCallbacks(settled)
        values.finish()
        view?.removeOnLayoutChangeListener(layout)
        view = null
        activity.contentResolver.unregisterContentObserver(motion)
    }
}
