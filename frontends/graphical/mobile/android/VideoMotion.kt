package dev.dioxus.main

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.graphics.Color
import android.graphics.Outline
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.view.View
import android.view.ViewOutlineProvider
import android.view.animation.PathInterpolator
import androidx.core.view.OneShotPreDrawListener

/** One native flight; decoder readiness never starts a second presentation. */
internal class VideoMotion(
    private val root: View,
    private val media: View,
    private val chrome: List<View>,
    private val source: RectF?,
    private val reduced: Boolean,
) {
    private val backdrop = ColorDrawable(Color.rgb(12, 12, 14))
    private var animator: ValueAnimator? = null
    private var firstDraw: OneShotPreDrawListener? = null
    private var progress = 0f
    private var closing = false
    private var stopped = false
    private var from = RectF()
    private var destination = RectF()
    private var displayed = RectF()
    private var startProgress = 0f
    private var radius = 0f
    private val clip = Rect()
    private val location = IntArray(2)
    private val layout = View.OnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
        if (!stopped && !displayed.isEmpty) {
            // Keep the visible frame stationary when metadata/insets change the
            // fit, then use the remaining flight to reach the new destination.
            from.set(displayed); startProgress = progress
            if (!closing) destination.set(fit())
            if (animator == null && !closing) displayed.set(destination)
            apply()
        }
    }

    init {
        root.background = backdrop
        root.alpha = 0f
        media.clipToOutline = true
        media.outlineProvider = object : ViewOutlineProvider() {
            override fun getOutline(view: View, outline: Outline) { outline.setRoundRect(clip, radius) }
        }
        media.addOnLayoutChangeListener(layout)
    }

    private fun fit(): RectF {
        root.getLocationOnScreen(location)
        return RectF((location[0] + media.left).toFloat(), (location[1] + media.top).toFloat(),
            (location[0] + media.right).toFloat(), (location[1] + media.bottom).toFloat())
    }

    fun open() {
        firstDraw = OneShotPreDrawListener.add(root) {
            firstDraw = null
            if (!stopped && !closing) {
                destination.set(fit())
                from.set(source ?: RectF(destination).apply { offset(root.width.toFloat(), 0f) })
                displayed.set(from)
                apply(); root.alpha = 1f
                animate(1f) {}
            }
        }
    }

    fun close(done: () -> Unit) {
        closing = true
        if (displayed.isEmpty) { stop(); done(); return }
        from.set(displayed)
        destination.set(source ?: RectF(fit()).apply { offset(root.width.toFloat(), 0f) })
        animate(0f, done)
    }

    private fun animate(target: Float, done: () -> Unit) {
        animator?.removeAllListeners(); animator?.cancel()
        startProgress = progress
        if (reduced || (Build.VERSION.SDK_INT >= 26 && !ValueAnimator.areAnimatorsEnabled())) {
            progress = target; displayed.set(destination); apply(); animator = null; done(); return
        }
        val next = ValueAnimator.ofFloat(progress, target).apply {
            duration = (240 * kotlin.math.abs(target - progress)).toLong().coerceAtLeast(1)
            interpolator = PathInterpolator(0.23f, 1f, 0.32f, 1f)
            addUpdateListener {
                progress = it.animatedValue as Float
                val span = target - startProgress
                val t = if (span == 0f) 1f else ((progress - startProgress) / span).coerceIn(0f, 1f)
                displayed.set(from.left + (destination.left - from.left) * t,
                    from.top + (destination.top - from.top) * t,
                    from.right + (destination.right - from.right) * t,
                    from.bottom + (destination.bottom - from.bottom) * t)
                apply()
            }
            addListener(object : AnimatorListenerAdapter() {
                override fun onAnimationEnd(animation: Animator) { animator = null; done() }
            })
        }
        animator = next
        next.start()
    }

    private fun apply() {
        val base = fit()
        if (base.isEmpty || displayed.isEmpty) return
        // Uniform cover plus clipping, never nonuniform video stretching.
        val scale = maxOf(displayed.width() / base.width(), displayed.height() / base.height())
        media.pivotX = media.width / 2f; media.pivotY = media.height / 2f
        media.scaleX = scale; media.scaleY = scale
        media.translationX = displayed.centerX() - base.centerX()
        media.translationY = displayed.centerY() - base.centerY()
        val x = ((base.width() - displayed.width() / scale) / 2f).coerceAtLeast(0f)
        val y = ((base.height() - displayed.height() / scale) / 2f).coerceAtLeast(0f)
        clip.set(x.toInt(), y.toInt(), (base.width() - x).toInt(), (base.height() - y).toInt())
        media.clipBounds = clip
        radius = if (source == null) 0f else 12f * root.resources.displayMetrics.density * (1f - progress) / scale
        media.invalidateOutline()
        backdrop.alpha = (255 * progress).toInt()
        chrome.forEach { it.alpha = progress }
    }

    fun stop() {
        stopped = true
        firstDraw?.removeListener(); firstDraw = null
        animator?.removeAllListeners(); animator?.cancel(); animator = null
        media.removeOnLayoutChangeListener(layout)
    }
}
