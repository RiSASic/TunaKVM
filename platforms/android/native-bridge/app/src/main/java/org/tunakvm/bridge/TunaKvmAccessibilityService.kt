package org.tunakvm.bridge

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import kotlin.math.max
import kotlin.math.min

/**
 * 零 Root 实现「模式 4：电脑键鼠跨屏控制安卓平板/手机」：
 * - 利用 TYPE_ACCESSIBILITY_OVERLAY 绘制极轻量系统悬浮光标（无需额外悬浮窗权限）
 * - 利用 dispatchGesture 执行左键点击、长按拖拽与滚轮滚动
 * - 利用 GLOBAL_ACTION_BACK / HOME 映射右键返回与中键主页
 */
class TunaKvmAccessibilityService : AccessibilityService() {
    companion object {
        @Volatile
        var instance: TunaKvmAccessibilityService? = null
            private set

        fun isRunning(): Boolean = instance != null
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var windowManager: WindowManager? = null
    private var cursorView: CursorOverlayView? = null
    private var cursorParams: WindowManager.LayoutParams? = null
    private var cursorVisible = false

    @Volatile var cursorX = 400f
    @Volatile var cursorY = 400f
    private var screenW = 1920f
    private var screenH = 1080f
    private var leftDown = false
    private val heldKeys = mutableMapOf<Int, Long>()

    override fun onServiceConnected() {
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            serviceInfo = serviceInfo.apply {
                flags = flags or android.accessibilityservice.AccessibilityServiceInfo.FLAG_INPUT_METHOD_EDITOR
            }
        }
        super.onServiceConnected()
        windowManager = getSystemService(WINDOW_SERVICE) as WindowManager
        val dm = resources.displayMetrics
        screenW = dm.widthPixels.toFloat().coerceAtLeast(320f)
        screenH = dm.heightPixels.toFloat().coerceAtLeast(320f)
        cursorX = screenW / 2f
        cursorY = screenH / 2f
        instance = this
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {}
    override fun onConfigurationChanged(newConfig: android.content.res.Configuration) {
        super.onConfigurationChanged(newConfig)
        hideCursor()
    }
    override fun onInterrupt() { hideCursor() }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        disconnect()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        disconnect()
        super.onDestroy()
    }

    private fun disconnect() {
        hideCursor()
        mainHandler.removeCallbacksAndMessages(null)
        pending.clear()
        busy = false
        if (instance === this) {
            instance = null
            if (EntityControlManager.enabled) EntityControlManager.stop(this, false)
            if (MediaBridgeManager.isAnyActive()) MediaBridgeManager.stopAll(this)
        }
    }

    val cursorReady get() = cursorVisible && cursorView?.parent != null

    fun showCursor() {
        check(Looper.myLooper() == Looper.getMainLooper())
        if (cursorVisible) return
        val wm = windowManager ?: return
        val dm = resources.displayMetrics
        screenW = dm.widthPixels.toFloat().coerceAtLeast(320f)
        screenH = dm.heightPixels.toFloat().coerceAtLeast(320f)
        val view = CursorOverlayView(this)
        val params = WindowManager.LayoutParams(
            44,
            44,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = cursorX.toInt()
            y = cursorY.toInt()
        }
        runCatching {
            wm.addView(view, params)
            cursorView = view
            cursorParams = params
            cursorVisible = true
        }
    }

    fun hideCursor() {
        check(Looper.myLooper() == Looper.getMainLooper())
        pending.removeAll { !it.release }
        releaseKeys()
        leftDown = false
        endContinuation()
        if (!cursorVisible) return
        runCatching {
            cursorView?.let { windowManager?.removeView(it) }
        }
        cursorView = null
        cursorParams = null
        cursorVisible = false
        leftDown = false
    }

    private var drag: GestureDescription.StrokeDescription? = null
    private var dragX = 0f
    private var dragY = 0f

    private fun endContinuation() {
        val previous = drag ?: return
        drag = null
        val path = Path().apply { moveTo(dragX, dragY) }
        enqueue(previous.continueStroke(path, 0, 16, false), release = true)
    }

    private fun dragStep() {
        if (!leftDown || busy || pending.isNotEmpty()) return
        val previous = drag ?: return
        if (cursorX == dragX && cursorY == dragY) return
        val path = Path().apply { moveTo(dragX, dragY); lineTo(cursorX, cursorY) }
        val stroke = previous.continueStroke(path, 0, 24, true)
        drag = stroke
        dragX = cursorX
        dragY = cursorY
        enqueue(stroke)
    }

    fun moveBy(dx: Float, dy: Float) {
        cursorX = min(screenW - 2f, max(0f, cursorX + dx))
        cursorY = min(screenH - 2f, max(0f, cursorY + dy))
        updateCursorPosition()
        dragStep()
    }

    fun placeAt(x: Float, y: Float) {
        cursorX = min(screenW - 2f, max(0f, x))
        cursorY = min(screenH - 2f, max(0f, y))
        showCursor()
        updateCursorPosition()
    }

    private var positionQueued = false
    private fun updateCursorPosition() {
        if (positionQueued) return
        positionQueued = true
        mainHandler.post {
            positionQueued = false
            if (!cursorVisible) return@post
            val params = cursorParams ?: return@post
            val view = cursorView ?: return@post
            params.x = cursorX.toInt()
            params.y = cursorY.toInt()
            runCatching { windowManager?.updateViewLayout(view, params) }.onFailure { hideCursor() }
        }
    }

    // Accessibility IME events are scoped to the current editor, not system-wide injection.
    private fun keyCode(vk: Int): Int? = when (vk) {
        in 65..90 -> KeyEvent.KEYCODE_A + vk - 65
        in 48..57 -> KeyEvent.KEYCODE_0 + vk - 48
        8 -> KeyEvent.KEYCODE_DEL
        9 -> KeyEvent.KEYCODE_TAB
        13 -> KeyEvent.KEYCODE_ENTER
        16, 160 -> KeyEvent.KEYCODE_SHIFT_LEFT
        161 -> KeyEvent.KEYCODE_SHIFT_RIGHT
        17, 162 -> KeyEvent.KEYCODE_CTRL_LEFT
        163 -> KeyEvent.KEYCODE_CTRL_RIGHT
        18, 164 -> KeyEvent.KEYCODE_ALT_LEFT
        165 -> KeyEvent.KEYCODE_ALT_RIGHT
        27 -> KeyEvent.KEYCODE_ESCAPE
        32 -> KeyEvent.KEYCODE_SPACE
        35 -> KeyEvent.KEYCODE_MOVE_END
        36 -> KeyEvent.KEYCODE_MOVE_HOME
        37 -> KeyEvent.KEYCODE_DPAD_LEFT
        38 -> KeyEvent.KEYCODE_DPAD_UP
        39 -> KeyEvent.KEYCODE_DPAD_RIGHT
        40 -> KeyEvent.KEYCODE_DPAD_DOWN
        46 -> KeyEvent.KEYCODE_FORWARD_DEL
        else -> null
    }

    private fun releaseKeys() {
        heldKeys.keys.toList().asReversed().forEach { sendEditorKey(it, false) }
        heldKeys.clear()
    }

    private fun sendEditorKey(code: Int, down: Boolean) {
        if (android.os.Build.VERSION.SDK_INT < 33) return
        val now = android.os.SystemClock.uptimeMillis()
        val connection = inputMethod?.currentInputConnection ?: run {
            heldKeys.clear()
            return
        }
        val start = if (down) heldKeys.getOrPut(code) { now } else heldKeys.remove(code) ?: return
        var meta = 0
        for (key in heldKeys.keys) {
            meta = meta or when (key) {
                KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.KEYCODE_SHIFT_RIGHT -> KeyEvent.META_SHIFT_ON
                KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_CTRL_RIGHT -> KeyEvent.META_CTRL_ON
                KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_ALT_RIGHT -> KeyEvent.META_ALT_ON
                else -> 0
            }
        }
        val action = if (down) KeyEvent.ACTION_DOWN else KeyEvent.ACTION_UP
        runCatching { connection.sendKeyEvent(KeyEvent(start, now, action, code, 0, meta)) }
            .onFailure { heldKeys.clear() }
    }

    fun acceptPacket(packet: org.json.JSONObject) {
        when (packet.optString("kind")) {
            "key" -> keyCode(packet.optInt("vk", -1))?.let {
                sendEditorKey(it, packet.opt("down") as? Boolean ?: return)
            }
            "motion" -> moveBy(packet.optInt("dx").toFloat(), packet.optInt("dy").toFloat())
            "wheel" -> handleWheel(packet.optInt("vertical").toFloat())
            "button" -> {
                val name = when (packet.optInt("button", -1)) {
                    0 -> "left"
                    1 -> "right"
                    2 -> "middle"
                    else -> return
                }
                handleButton(name, packet.opt("down") as? Boolean ?: return)
            }
        }
    }

    private fun handleButton(button: String, down: Boolean) {
        when (button.lowercase()) {
            "left", "1" -> {
                if (down && !leftDown) {
                    leftDown = true
                    // A stationary pointer must remain down for Android's long-press timer.
                    dragX = cursorX
                    dragY = cursorY
                    val path = Path().apply { moveTo(dragX, dragY) }
                    val first = GestureDescription.StrokeDescription(path, 0, 32, true)
                    drag = first
                    enqueue(first)
                } else if (!down && leftDown) {
                    leftDown = false
                    val previous = drag ?: return
                    drag = null
                    val path = Path().apply {
                        moveTo(dragX, dragY)
                        if (dragX != cursorX || dragY != cursorY) lineTo(cursorX, cursorY)
                    }
                    enqueue(previous.continueStroke(path, 0, 16, false), release = true)
                }
            }
            "right", "2" -> {
                if (!down) performGlobalAction(GLOBAL_ACTION_BACK)
            }
            "middle", "3" -> {
                if (!down) performGlobalAction(GLOBAL_ACTION_HOME)
            }
        }
    }

    fun handleWheel(deltaY: Float) {
        if (leftDown) return
        val dy = (deltaY * 1.8f).coerceIn(-360f, 360f)
        if (kotlin.math.abs(dy) < 4f) return
        val y2 = min(screenH - 10f, max(10f, cursorY + dy))
        performSwipe(cursorX, cursorY, cursorX, y2, 120L)
    }

    private fun performSwipe(x1: Float, y1: Float, x2: Float, y2: Float, durationMs: Long) {
        val path = Path().apply {
            moveTo(x1, y1)
            lineTo(x2, y2)
        }
        val stroke = GestureDescription.StrokeDescription(path, 0, durationMs)
        enqueue(stroke)
    }

    private data class Segment(val stroke: GestureDescription.StrokeDescription, val release: Boolean)
    private val pending = java.util.ArrayDeque<Segment>()
    private var busy = false

    private fun enqueue(stroke: GestureDescription.StrokeDescription, release: Boolean = false) {
        pending.addLast(Segment(stroke, release))
        pump()
    }

    private fun pump() {
        if (busy) return
        val stroke = pending.pollFirst()?.stroke ?: return
        busy = true
        val callback = object : GestureResultCallback() {
            override fun onCompleted(gestureDescription: GestureDescription) = finishGesture(true)
            override fun onCancelled(gestureDescription: GestureDescription) = finishGesture(false)
        }
        val gesture = GestureDescription.Builder().addStroke(stroke).build()
        if (!runCatching { dispatchGesture(gesture, callback, mainHandler) }.getOrDefault(false)) {
            finishGesture(false)
        }
    }

    private fun finishGesture(success: Boolean) {
        if (instance !== this) return
        busy = false
        if (!success) {
            pending.clear()
            drag = null
            leftDown = false
            hideCursor()
            android.util.Log.w("TunaKVM", "手势被取消或拒绝，停止续租")
        }
        mainHandler.post { pump(); dragStep() }
    }

    private class CursorOverlayView(context: android.content.Context) : View(context) {
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            style = Paint.Style.FILL
        }
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.parseColor("#111827")
            style = Paint.Style.STROKE
            strokeWidth = 3f
        }
        private val arrow = Path().apply {
            moveTo(4f, 4f)
            lineTo(4f, 36f)
            lineTo(13f, 28f)
            lineTo(20f, 40f)
            lineTo(25f, 37f)
            lineTo(18f, 25f)
            lineTo(29f, 25f)
            close()
        }

        override fun onDraw(canvas: Canvas) {
            canvas.drawPath(arrow, fillPaint)
            canvas.drawPath(arrow, strokePaint)
        }
    }
}
