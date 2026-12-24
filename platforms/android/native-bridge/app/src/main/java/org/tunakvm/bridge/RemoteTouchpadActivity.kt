package org.tunakvm.bridge

import android.app.Activity
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.WindowManager
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.sign

/**
 * macOS 逻辑重构触控板（Alpha 3）：
 * - 独立后台输入线程 + 移动/滚动合并队列（零 UI 主线程网络阻塞、零滚轮积压卡顿）
 * - 真实远端鼠标指针控制 + 底部清晰的独立左键 / 右键视觉点击区（可开关）
 * - 单指：移动 / 轻点左键 / 双击 / 按住拖动 / 可选拖动锁定
 * - 双指：垂直/水平平滑惯性滚动（支持自然滚动/传统滚动切换与动态方向示意）、双指轻点右键、捏合/张开缩放
 * - 三指：左右滑动切全屏应用/桌面空间、上滑调度中心/任务视图、下滑显示桌面
 * - 四指/五指：向内捏合/向外张开（显示桌面 / 启动台或开始菜单）
 * - 媒体外设（麦克风/扬声器/摄像头）已彻底迁出触控板区，归属独立媒体模块
 */
class RemoteTouchpadActivity : Activity(), NativeBridge.Callback {
    private lateinit var statusText: TextView
    private lateinit var latencyText: TextView
    private lateinit var scrollDirHint: TextView
    private lateinit var mouseBtnRow: LinearLayout
    private lateinit var textInput: EditText

    private var client = 0L
    private var hostAlias = ""
    private var hostAddress = ""
    private var hostCert = ""
    private var online = false
    @Volatile private var foreground=false

    // 可配置手势与鼠标参数
    private var sensitivity = 1.6f
    private var acceleration = 1.15f
    private var naturalScrolling = true
    private var tapToClick = true
    private var dragLock = false
    private var showMouseButtons = true
    private var targetIsMac = false

    // 独立后台输入线程：按键可靠队列 + 移动/滚动合并槽位（防积压）
    private val inputRunning = AtomicBoolean(true)
    private val reliableQueue = LinkedBlockingQueue<String>(256)
    private val pendingDelta = AtomicReference(DoubleArray(4)) // dx, dy, wheelX, wheelY
    private val currentButtons = AtomicInteger(0)
    private val lastInputLatencyMs = AtomicInteger(0)
    private val uiHandler = Handler(Looper.getMainLooper())

    // 惯性滚动状态
    private var flingVx = 0f
    private var flingVy = 0f
    private val flingRunnable = object : Runnable {
        override fun run() {
            if (abs(flingVx) < 0.15f && abs(flingVy) < 0.15f) {
                flingVx = 0f
                flingVy = 0f
                return
            }
            val dir = if (naturalScrolling) 1.0 else -1.0
            enqueueMotion(0.0, 0.0, flingVx * dir * 0.25, flingVy * dir * 0.25)
            flingVx *= 0.86f
            flingVy *= 0.86f
            uiHandler.postDelayed(this, 16L)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        DisplayPeer.close()
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "远程主机" }
        hostAddress = intent.getStringExtra("host_address").orEmpty()
        hostCert = intent.getStringExtra("host_cert").orEmpty()
        targetIsMac = hostAlias.contains("mac", ignoreCase = true)

        startInputWorker()
        setContentView(buildUi())
        connectHost()
    }

    private fun clearInput() {
        currentButtons.set(0)
        pendingDelta.set(DoubleArray(4))
        reliableQueue.clear()
        online=false
    }
    override fun onPause() {
        foreground=false
        clearInput()
        if (client!=0L) runCatching { NativeBridge.requestInputFocus(client,false) }
        super.onPause()
    }
    override fun onResume() {
        super.onResume()
        foreground=true
        if (client!=0L) runCatching { NativeBridge.requestInputFocus(client,true) }
    }
    override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
        if (ev.actionMasked==MotionEvent.ACTION_DOWN && foreground && !online && client!=0L)
            runCatching { NativeBridge.requestInputFocus(client,true) }
        return super.dispatchTouchEvent(ev)
    }

    private fun startInputWorker() {
        Thread({
            while (inputRunning.get()) {
                val c = client
                if (c == 0L) {
                    Thread.sleep(20)
                    continue
                }
                // 1. 优先清空有序可靠事件（点击、按下、释放、组合键、文本）
                var reliable = reliableQueue.poll()
                while (reliable != null) {
                    val t0 = System.nanoTime()
                    runCatching { NativeBridge.sendInput(c, reliable!!) }
                    lastInputLatencyMs.set(((System.nanoTime() - t0) / 1_000_000L).toInt())
                    reliable = reliableQueue.poll()
                }
                // 2. 合并发送最新鼠标位移与滚动（绝不积压过时滚动/移动）
                val merged = pendingDelta.getAndSet(DoubleArray(4))
                if (merged[0] != 0.0 || merged[1] != 0.0 || merged[2] != 0.0 || merged[3] != 0.0) {
                    val t0 = System.nanoTime()
                    val frame = JSONObject()
                        .put("type", "INPUT_POINTER")
                        .put("dx", merged[0])
                        .put("dy", merged[1])
                        .put("buttons", currentButtons.get())
                        .put("wheel", JSONArray().put(merged[2]).put(merged[3]))
                    runCatching { NativeBridge.sendInput(c, frame.toString()) }
                    lastInputLatencyMs.set(((System.nanoTime() - t0) / 1_000_000L).toInt())
                }
                Thread.sleep(6) // ~166Hz 采样派发
            }
        }, "tunakvm-touchpad-input").start()
    }

    private fun enqueueMotion(dx: Double, dy: Double, wx: Double, wy: Double) {
        while (true) {
            val cur = pendingDelta.get()
            val next = doubleArrayOf(cur[0] + dx, cur[1] + dy, cur[2] + wx, cur[3] + wy)
            if (pendingDelta.compareAndSet(cur, next)) break
        }
    }

    private fun enqueueReliable(json: String) {
        reliableQueue.offer(json)
    }

    private fun sendMouseButton(mask: Int, down: Boolean) {
        val prev = currentButtons.get()
        val next = if (down) (prev or mask) else (prev and mask.inv())
        currentButtons.set(next)
        val frame = JSONObject()
            .put("type", "INPUT_POINTER")
            .put("dx", 0.0)
            .put("dy", 0.0)
            .put("buttons", next)
            .put("wheel", JSONArray().put(0.0).put(0.0))
        enqueueReliable(frame.toString())
    }

    private fun clickButton(mask: Int) {
        sendMouseButton(mask, true)
        sendMouseButton(mask, false)
    }

    private fun sendShortcut(usage: Int, modifiers: Int) {
        val down = JSONObject()
            .put("type", "INPUT_KEY").put("usage", usage).put("down", true)
            .put("modifiers", modifiers).put("mapping", "smart")
        val up = JSONObject()
            .put("type", "INPUT_KEY").put("usage", usage).put("down", false)
            .put("modifiers", modifiers).put("mapping", "smart")
        enqueueReliable(down.toString())
        enqueueReliable(up.toString())
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun rounded(fill: Int, stroke: Int = Color.TRANSPARENT, r: Int = 10) = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(r).toFloat()
        if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
    }

    private fun buildUi(): View {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#111318"))
            setPadding(dp(12), dp(12), dp(12), dp(12))
        }

        // 顶部状态栏
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        statusText = TextView(this).apply {
            text = "触控板 · 正在连接 $hostAlias…"
            setTextColor(Color.WHITE)
            textSize = 14f
            typeface = Typeface.DEFAULT_BOLD
        }
        latencyText = TextView(this).apply {
            text = "输入延迟 -- ms"
            setTextColor(Color.parseColor("#9CA3AF"))
            textSize = 11f
            setPadding(dp(8), 0, dp(8), 0)
        }
        val settingsBtn = makeBtn("手势设置") { showGestureSettingsDialog() }
        val closeBtn = makeBtn("退出") { disconnectAndFinish() }
        topBar.addView(statusText, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        topBar.addView(latencyText)
        topBar.addView(settingsBtn, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(34)).apply { rightMargin = dp(6) })
        topBar.addView(closeBtn, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(34)))
        root.addView(topBar, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(8) })

        // 动态滚动方向与手势提示条
        scrollDirHint = TextView(this).apply {
            text = currentScrollHintText()
            textSize = 11f
            setTextColor(Color.parseColor("#CBD5E1"))
            background = rounded(Color.parseColor("#1C2029"), Color.parseColor("#2A303D"), 8)
            setPadding(dp(10), dp(6), dp(10), dp(6))
        }
        root.addView(scrollDirHint, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(8) })

        // 文本直传条（INPUT_TEXT，支持中/日/英）
        val imeRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        textInput = EditText(this).apply {
            hint = "输入中文/日文/英文文本直传到远端光标…"
            setHintTextColor(Color.parseColor("#6B7280"))
            setTextColor(Color.WHITE)
            textSize = 13f
            background = rounded(Color.parseColor("#1C2029"), Color.parseColor("#2A303D"), 8)
            setPadding(dp(10), dp(8), dp(10), dp(8))
        }
        val sendTxtBtn = makeBtn("直传") {
            val txt = textInput.text.toString()
            if (txt.isNotEmpty()) {
                enqueueReliable(JSONObject().put("type", "INPUT_TEXT").put("commit_text", txt).put("composing_text", "").toString())
                textInput.setText("")
            }
        }
        imeRow.addView(textInput, LinearLayout.LayoutParams(0, dp(38), 1f).apply { rightMargin = dp(6) })
        imeRow.addView(sendTxtBtn, LinearLayout.LayoutParams(dp(68), dp(38)))
        root.addView(imeRow, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(8) })

        // 大面积 macOS 逻辑触控板区域
        val padView = createTrackpadSurface()
        root.addView(padView, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply { bottomMargin = dp(10) })

        // 底部清晰可点的独立左键 / 右键区域（参考截图与 UU 鼠标指针模式）
        mouseBtnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            visibility = if (showMouseButtons) View.VISIBLE else View.GONE
        }
        val leftKey = makeMouseKey("左键", 1)
        val rightKey = makeMouseKey("右键", 2)
        mouseBtnRow.addView(leftKey, LinearLayout.LayoutParams(0, dp(58), 1f).apply { rightMargin = dp(8) })
        mouseBtnRow.addView(rightKey, LinearLayout.LayoutParams(0, dp(58), 1f))
        root.addView(mouseBtnRow)

        // 定时刷新延迟显示
        uiHandler.postDelayed(object : Runnable {
            override fun run() {
                if (!isDestroyed) {
                    latencyText.text = "输入延迟 ${lastInputLatencyMs.get()} ms"
                    uiHandler.postDelayed(this, 600)
                }
            }
        }, 600)

        return root
    }

    private fun currentScrollHintText(): String {
        val dir = if (naturalScrolling) "自然滚动（双指上滑 → 内容上滚 ↑）" else "传统滚动（双指上滑 → 视图上移 ↓）"
        return "$dir · 双指轻点=右键 · 双指捏合=缩放 · 三指滑动=切换空间/任务视图 · 四指捏合=显示桌面"
    }

    private fun makeMouseKey(label: String, mask: Int): TextView = TextView(this).apply {
        text = label
        gravity = Gravity.CENTER
        textSize = 14f
        typeface = Typeface.DEFAULT_BOLD
        setTextColor(Color.WHITE)
        background = rounded(Color.parseColor("#1E2430"), Color.parseColor("#334155"), 12)
        setOnTouchListener { v, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    v.background = rounded(Color.parseColor("#2563EB"), Color.parseColor("#3B82F6"), 12)
                    sendMouseButton(mask, true)
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    v.background = rounded(Color.parseColor("#1E2430"), Color.parseColor("#334155"), 12)
                    sendMouseButton(mask, false)
                }
            }
            true
        }
    }

    private fun makeBtn(label: String, onClick: () -> Unit) = Button(this).apply {
        text = label
        textSize = 12f
        isAllCaps = false
        setTextColor(Color.WHITE)
        background = rounded(Color.parseColor("#2563EB"), Color.TRANSPARENT, 8)
        setPadding(dp(12), 0, dp(12), 0)
        setOnClickListener { onClick() }
    }

    private fun createTrackpadSurface(): View {
        return FrameLayout(this).apply {
            background = rounded(Color.parseColor("#181C24"), Color.parseColor("#2E3545"), 16)
            val centerHint = TextView(context).apply {
                text = "触控板区域\n单指移动/轻点 · 双指滚动/右键/缩放 · 三指切桌面 · 四指显示桌面"
                gravity = Gravity.CENTER
                textSize = 12f
                setTextColor(Color.parseColor("#4B5563"))
            }
            addView(centerHint, FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.CENTER))

            var downTime = 0L
            var maxPointers = 0
            var downX = 0f
            var downY = 0f
            var lastX = 0f
            var lastY = 0f
            var lastMidX = 0f
            var lastMidY = 0f
            var lastSpan = 0f
            var multiFired = false
            var dragActive = false
            var lastTapTime = 0L
            var vt: VelocityTracker? = null

            setOnTouchListener { _, e ->
                when (e.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        uiHandler.removeCallbacks(flingRunnable)
                        flingVx = 0f; flingVy = 0f
                        vt?.recycle(); vt = VelocityTracker.obtain(); vt?.addMovement(e)
                        downTime = e.eventTime
                        maxPointers = 1
                        downX = e.x; downY = e.y
                        lastX = e.x; lastY = e.y
                        multiFired = false
                        // 双击按住进入拖动
                        if (dragLock || (e.eventTime - lastTapTime in 40..280)) {
                            dragActive = true
                            sendMouseButton(1, true)
                        }
                    }
                    MotionEvent.ACTION_POINTER_DOWN -> {
                        maxPointers = maxOf(maxPointers, e.pointerCount)
                        if (dragActive) {
                            dragActive = false
                            sendMouseButton(1, false)
                        }
                        if (e.pointerCount >= 2) {
                            lastMidX = avgX(e); lastMidY = avgY(e)
                            lastSpan = span(e)
                        }
                    }
                    MotionEvent.ACTION_MOVE -> {
                        vt?.addMovement(e)
                        val count = e.pointerCount
                        maxPointers = maxOf(maxPointers, count)
                        if (count == 1 && maxPointers == 1) {
                            val rawDx = e.x - lastX
                            val rawDy = e.y - lastY
                            lastX = e.x; lastY = e.y
                            val speed = hypot(rawDx.toDouble(), rawDy.toDouble())
                            val gain = sensitivity * (1.0 + (speed / 28.0).coerceAtMost(1.8) * (acceleration - 1.0))
                            enqueueMotion(rawDx * gain, rawDy * gain, 0.0, 0.0)
                        } else if (count == 2) {
                            val mx = avgX(e); val my = avgY(e)
                            val curSpan = span(e)
                            val spanDelta = curSpan - lastSpan
                            if (abs(spanDelta) > dp(16)) {
                                // 双指捏合/张开缩放
                                val zoomIn = spanDelta > 0
                                sendShortcut(if (zoomIn) 0x2E else 0x2D, if (targetIsMac) 0x08 else 0x01)
                                lastSpan = curSpan
                            } else {
                                val dx = mx - lastMidX
                                val dy = my - lastMidY
                                val dir = if (naturalScrolling) 1.0 else -1.0
                                enqueueMotion(0.0, 0.0, dx * dir * 0.08, dy * dir * 0.08)
                            }
                            lastMidX = mx; lastMidY = my
                        } else if (count >= 3 && !multiFired) {
                            val mx = avgX(e); val my = avgY(e)
                            val totalDx = mx - lastMidX
                            val totalDy = my - lastMidY
                            val thresh = dp(48).toFloat()
                            if (count == 3 && (abs(totalDx) > thresh || abs(totalDy) > thresh)) {
                                multiFired = true
                                if (abs(totalDx) > abs(totalDy)) {
                                    // 三指左右：切换桌面空间 / 全屏应用
                                    val usage = if (totalDx > 0) 0x4F else 0x50 // Right / Left
                                    val mods = if (targetIsMac) 0x01 else (0x01 or 0x08) // Ctrl or Win+Ctrl
                                    sendShortcut(usage, mods)
                                } else if (totalDy < 0) {
                                    // 三指上滑：Mission Control / Windows Task View
                                    if (targetIsMac) sendShortcut(0x52, 0x01) else sendShortcut(0x2B, 0x08)
                                } else {
                                    // 三指下滑：显示桌面
                                    sendShortcut(0x07, 0x08) // Win+D / Cmd+D
                                }
                            } else if (count >= 4) {
                                val curSpan = span(e)
                                val sd = curSpan - lastSpan
                                if (abs(sd) > dp(42)) {
                                    multiFired = true
                                    if (sd < 0) {
                                        // 四指/五指向内捏合：显示桌面
                                        sendShortcut(0x07, 0x08)
                                    } else {
                                        // 四指/五指向外张开：启动台 / 开始菜单
                                        sendShortcut(0x2C, if (targetIsMac) 0x08 else 0x01)
                                    }
                                }
                            }
                        }
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                        val dt = e.eventTime - downTime
                        val moved = hypot((e.x - downX).toDouble(), (e.y - downY).toDouble())
                        if (dragActive) {
                            dragActive = false
                            sendMouseButton(1, false)
                        } else if (dt < 220 && moved < dp(12)) {
                            if (maxPointers == 1 && tapToClick) {
                                clickButton(1)
                                lastTapTime = e.eventTime
                            } else if (maxPointers == 2) {
                                clickButton(2)
                            }
                        } else if (maxPointers == 2) {
                            vt?.computeCurrentVelocity(16)
                            flingVx = (vt?.xVelocity ?: 0f).coerceIn(-25f, 25f) * 0.35f
                            flingVy = (vt?.yVelocity ?: 0f).coerceIn(-25f, 25f) * 0.35f
                            if (abs(flingVx) > 0.4f || abs(flingVy) > 0.4f) {
                                uiHandler.post(flingRunnable)
                            }
                        }
                        vt?.recycle(); vt = null
                        maxPointers = 0
                    }
                }
                true
            }
        }
    }

    private fun avgX(e: MotionEvent): Float {
        var s = 0f
        for (i in 0 until e.pointerCount) s += e.getX(i)
        return s / e.pointerCount.coerceAtLeast(1)
    }

    private fun avgY(e: MotionEvent): Float {
        var s = 0f
        for (i in 0 until e.pointerCount) s += e.getY(i)
        return s / e.pointerCount.coerceAtLeast(1)
    }

    private fun span(e: MotionEvent): Float {
        if (e.pointerCount < 2) return 0f
        return hypot((e.getX(0) - e.getX(1)).toDouble(), (e.getY(0) - e.getY(1)).toDouble()).toFloat()
    }

    private fun showGestureSettingsDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(14), dp(20), dp(8))
        }
        fun addSwitch(label: String, checked: Boolean, onToggle: (Boolean) -> Unit) {
            val sw = Switch(this).apply {
                text = label
                isChecked = checked
                setOnCheckedChangeListener { _, v -> onToggle(v) }
            }
            box.addView(sw)
        }
        addSwitch("自然滚动（默认匹配 macOS 方向）", naturalScrolling) {
            naturalScrolling = it
            scrollDirHint.text = currentScrollHintText()
        }
        addSwitch("显示底部鼠标左键/右键区域", showMouseButtons) {
            showMouseButtons = it
            mouseBtnRow.visibility = if (it) View.VISIBLE else View.GONE
        }
        addSwitch("单指轻点即左键点击", tapToClick) { tapToClick = it }
        addSwitch("拖动锁定（单指按住直接拖动）", dragLock) { dragLock = it }
        addSwitch("目标为 macOS（三指/缩放使用 macOS 快捷键）", targetIsMac) { targetIsMac = it }

        android.app.AlertDialog.Builder(this)
            .setTitle("触控板与手势设置")
            .setView(box)
            .setPositiveButton("完成", null)
            .show()
    }

    private fun connectHost() {
        if (hostAddress.isBlank() || hostCert.isBlank()) {
            statusText.text = "触控板 · 缺少主机地址或证书"
            return
        }
        Thread {
            val cfg = JSONObject()
                .put("address", hostAddress)
                .put("identity_dir", HostStore.identityDir(this).absolutePath)
                .put("peer_certificate", hostCert)
                .put("codecs", org.json.JSONArray().put("h264"))
                .put("width", 1920)
                .put("height", 1080)
                .put("auto_exit_secs", 0)
                .put("receive_input_only", false)
                .toString()
            var errMsg: String? = null
            val handle = try {
                FeatureSession.connect(cfg, this)
            } catch (t: Throwable) {
                errMsg = t.message ?: t.javaClass.simpleName
                0L
            }
            if (handle != 0L) {
                client = handle
                runCatching { NativeBridge.requestInputFocus(handle,foreground) }

                runOnUiThread { statusText.text = "等待控制确认 · $hostAlias" }
            } else {
                val detail = errMsg?.take(90) ?: "请确认电脑端 TunaKVM 已开启"
                runOnUiThread { statusText.text = "连接失败 · $hostAlias ($detail)" }
            }
        }.start()
    }

    private fun disconnectAndFinish() {
        inputRunning.set(false)
        uiHandler.removeCallbacksAndMessages(null)
        val c = client
        client = 0L
        if (c != 0L) {
            Thread {
                runCatching { NativeBridge.sendInput(c, """{"type":"INPUT_RELEASE_ALL"}""") }
                runCatching { FeatureSession.disconnect(c) }
            }.start()
        }
        finish()
    }

    override fun onDestroy() {
        inputRunning.set(false)
        uiHandler.removeCallbacksAndMessages(null)
        val c = client
        client = 0L
        if (c != 0L) Thread { runCatching { FeatureSession.disconnect(c) } }.start()
        super.onDestroy()
    }

    override fun onData(mime: String, bytes: ByteArray) {}

    override fun onState(json: String) {
        runCatching {
            val obj = JSONObject(json)
            if (obj.optString("state") in listOf("connecting","disconnected","stopped") ||
                obj.optString("event") == "input.released") {
                clearInput()
                runOnUiThread { statusText.text = "已释放控制 · 轻触重新申请" }
            }
            if (obj.optString("event") == "input.granted") {
                online = true
                runOnUiThread { statusText.text = "触控板已连接 · $hostAlias" }
            }
        }
    }

    override fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long) {
        NativeBridge.releaseFrame(token)
    }
}
