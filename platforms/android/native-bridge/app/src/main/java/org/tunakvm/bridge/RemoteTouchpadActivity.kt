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
import android.view.View
import android.view.WindowManager
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import kotlin.math.hypot

class RemoteTouchpadActivity : Activity(), NativeBridge.Callback {
    private lateinit var statusText: TextView
    private lateinit var textInput: EditText
    private var client = 0L
    private var networkCallback: android.net.ConnectivityManager.NetworkCallback? = null
    private var hostAlias = ""
    private var hostAddress = ""
    private var hostCert = ""
    private var audioReceive = false
    private val latchedMods = mutableSetOf<Int>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "远程主机" }
        hostAddress = intent.getStringExtra("host_address").orEmpty()
        hostCert = intent.getStringExtra("host_cert").orEmpty()

        setContentView(buildUi())
        connectHost()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun rounded(fill: Int, stroke: Int = Color.TRANSPARENT, r: Int = 10): GradientDrawable {
        return GradientDrawable().apply {
            setColor(fill)
            cornerRadius = dp(r).toFloat()
            if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
        }
    }

    private fun buildUi(): View {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#0F172A"))
            setPadding(dp(12), dp(14), dp(12), dp(14))
        }

        // 顶部状态与控制栏
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        statusText = TextView(this).apply {
            text = "正在连接 $hostAlias…"
            setTextColor(Color.WHITE)
            textSize = 13f
            typeface = Typeface.DEFAULT_BOLD
        }
        val audioBtn = makeToolBtn("听声音: 关") { btn ->
            audioReceive = !audioReceive
            btn.text = if (audioReceive) "听声音: 开" else "听声音: 关"
            if (client != 0L) NativeBridge.setAudio(client, false, audioReceive)
        }
        val closeBtn = makeToolBtn("断开") { _ ->
            disconnectAndFinish()
        }
        topBar.addView(statusText, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        topBar.addView(audioBtn)
        topBar.addView(closeBtn)
        root.addView(topBar, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(10) })

        // 中文/日文软键盘直传输入条（INPUT_TEXT）
        val imeRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        textInput = EditText(this).apply {
            hint = "输入中文/日文/英文文本，点右侧直传…"
            setTextColor(Color.WHITE)
            setHintTextColor(Color.parseColor("#94A3B8"))
            textSize = 13f
            background = rounded(Color.parseColor("#1E293B"), Color.parseColor("#334155"), 8)
            setPadding(dp(10), dp(8), dp(10), dp(8))
        }
        val sendTextBtn = Button(this).apply {
            text = "发送文本"
            isAllCaps = false
            textSize = 12f
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#2563EB"), r = 8)
            setOnClickListener {
                val content = textInput.text.toString()
                if (content.isNotEmpty()) {
                    sendFrame(JSONObject().put("type", "INPUT_TEXT").put("commit_text", content).put("composing_text", ""))
                    textInput.setText("")
                }
            }
        }
        imeRow.addView(textInput, LinearLayout.LayoutParams(0, dp(40), 1f).apply { marginEnd = dp(6) })
        imeRow.addView(sendTextBtn, LinearLayout.LayoutParams(dp(82), dp(40)))
        root.addView(imeRow, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(10) })

        // 大面积远程触控板（单指移动/点击、双指右键/滚动、三指切换）
        val touchpad = TouchpadView().apply {
            background = rounded(Color.parseColor("#1E293B"), Color.parseColor("#334155"), 16)
        }
        root.addView(touchpad, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            0,
            1f
        ).apply { bottomMargin = dp(10) })

        // 左右鼠标实体按键
        val mouseRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        mouseRow.addView(makeMouseBtn("左键", 1), LinearLayout.LayoutParams(0, dp(42), 1f).apply { marginEnd = dp(6) })
        mouseRow.addView(makeMouseBtn("右键", 2), LinearLayout.LayoutParams(0, dp(42), 1f))
        root.addView(mouseRow, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(8) })

        // 常用组合键工具栏（Ctrl / Alt / Win-Cmd / Shift / Tab / Esc / F12）
        val modScroll = HorizontalScrollView(this).apply { isHorizontalScrollBarEnabled = false }
        val modRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        modRow.addView(makeModToggle("Ctrl", 224))
        modRow.addView(makeModToggle("Alt", 226))
        modRow.addView(makeModToggle("Win/Cmd", 227))
        modRow.addView(makeModToggle("Shift", 225))
        modRow.addView(makeTapKey("Tab", 43))
        modRow.addView(makeTapKey("Esc", 41))
        modRow.addView(makeTapKey("Enter", 40))
        modRow.addView(makeTapKey("F12", 69))
        modScroll.addView(modRow)
        root.addView(modScroll)

        return root
    }

    private fun makeToolBtn(label: String, onClick: (Button) -> Unit): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            textSize = 11f
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#334155"), r = 8)
            setPadding(dp(10), dp(4), dp(10), dp(4))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(34)
            ).apply { marginStart = dp(6) }
            setOnClickListener { onClick(this) }
        }
    }

    private fun makeMouseBtn(label: String, mask: Int): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#334155"), r = 10)
            setOnTouchListener { _, event ->
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> sendPointer(0.0, 0.0, mask, 0.0)
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> sendPointer(0.0, 0.0, 0, 0.0)
                }
                true
            }
        }
    }

    private fun makeModToggle(label: String, hidUsage: Int): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            textSize = 12f
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#334155"), r = 8)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(38)
            ).apply { marginEnd = dp(6) }
            setOnClickListener {
                val active = if (latchedMods.contains(hidUsage)) {
                    latchedMods.remove(hidUsage)
                    false
                } else {
                    latchedMods.add(hidUsage)
                    true
                }
                background = rounded(if (active) Color.parseColor("#2563EB") else Color.parseColor("#334155"), r = 8)
                sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", hidUsage).put("down", active).put("modifiers", 0).put("mapping", "smart"))
            }
        }
    }

    private fun makeTapKey(label: String, hidUsage: Int): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            textSize = 12f
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#1E293B"), Color.parseColor("#475569"), 8)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(38)
            ).apply { marginEnd = dp(6) }
            setOnClickListener {
                sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", hidUsage).put("down", true).put("modifiers", 0).put("mapping", "smart"))
                sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", hidUsage).put("down", false).put("modifiers", 0).put("mapping", "smart"))
            }
        }
    }

    private fun connectHost() {
        if (hostAddress.isEmpty() || hostCert.isEmpty()) return
        val cfg = JSONObject()
            .put("identity_dir", HostStore.identityDir(this).absolutePath)
            .put("peer_certificate", hostCert)
            .put("address", hostAddress)
            .put("codecs", JSONArray().put("h264"))
            .put("width", 1280)
            .put("height", 720)
            .put("auto_exit_secs", 0)
        runCatching {
            client = NativeBridge.connect(cfg.toString(), this)
            networkCallback = NetworkDiscoveryHelper.registerNetworkCallback(this) {
                if (client != 0L) NativeBridge.reconnectNow(client)
            }
        }.onFailure { err ->
            statusText.text = "连接失败: ${err.message}"
        }
    }

    private fun sendFrame(frame: JSONObject) {
        if (client != 0L) NativeBridge.sendInput(client, frame.toString())
    }

    private fun sendPointer(dx: Double, dy: Double, buttons: Int, wheelY: Double) {
        sendFrame(
            JSONObject()
                .put("type", "INPUT_POINTER")
                .put("dx", dx)
                .put("dy", dy)
                .put("buttons", buttons)
                .put("wheel", JSONArray().put(0.0).put(wheelY))
        )
    }

    private fun disconnectAndFinish() {
        NetworkDiscoveryHelper.unregisterNetworkCallback(this, networkCallback)
        networkCallback = null
        latchedMods.clear()
        if (client != 0L) {
            runCatching { sendFrame(JSONObject().put("type", "INPUT_RELEASE_ALL")) }
            NativeBridge.disconnect(client)
            client = 0L
        }
        TunaKvmForegroundService.stop(this)
        finish()
    }

    override fun onDestroy() {
        NetworkDiscoveryHelper.unregisterNetworkCallback(this, networkCallback)
        networkCallback = null
        latchedMods.clear()
        if (client != 0L) {
            runCatching { sendFrame(JSONObject().put("type", "INPUT_RELEASE_ALL")) }
            NativeBridge.disconnect(client)
            client = 0L
        }
        TunaKvmForegroundService.stop(this)
        super.onDestroy()
    }

    override fun onData(mime: String, bytes: ByteArray) {}

    override fun onState(json: String) {
        val state = runCatching { JSONObject(json) }.getOrNull() ?: return
        Handler(Looper.getMainLooper()).post {
            when (state.optString("state")) {
                "connecting" -> statusText.text = "正在连接 $hostAlias…"
                "connected" -> statusText.text = "已连接 $hostAlias（遥控触控板就绪）"
                "disconnected" -> {
                    latchedMods.clear()
                    val err = state.optString("error")
                    statusText.text = if (err.isNotBlank()) "断开重连中 · $err" else "连接中断，正在自动重连 $hostAlias…"
                }
                "stopped" -> statusText.text = "已断开"
            }
        }
    }

    override fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long) {
        NativeBridge.releaseFrame(token)
    }

    inner class TouchpadView : FrameLayout(this@RemoteTouchpadActivity) {
        private var downX = 0f
        private var downY = 0f
        private var lastX = 0f
        private var lastY = 0f
        private var maxPointers = 0
        private var movedDist = 0f

        init {
            addView(TextView(context).apply {
                text = "远程触控板\n单指移动 / 单击左键 · 双指滚动 / 轻点右键 · 三指切换任务"
                gravity = Gravity.CENTER
                textSize = 12f
                setTextColor(Color.parseColor("#64748B"))
            }, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT, Gravity.CENTER))
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = event.x
                    downY = event.y
                    lastX = event.x
                    lastY = event.y
                    maxPointers = 1
                    movedDist = 0f
                }
                MotionEvent.ACTION_POINTER_DOWN -> {
                    maxPointers = maxOf(maxPointers, event.pointerCount)
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (event.x - lastX)
                    val dy = (event.y - lastY)
                    movedDist += hypot(dx.toDouble(), dy.toDouble()).toFloat()
                    lastX = event.x
                    lastY = event.y
                    when (event.pointerCount) {
                        1 -> sendPointer(dx * 1.8, dy * 1.8, 0, 0.0)
                        2 -> sendPointer(0.0, 0.0, 0, dy * 2.4)
                    }
                }
                MotionEvent.ACTION_UP -> {
                    if (movedDist < 18f) {
                        val btnMask = if (maxPointers >= 2) 2 else 1
                        sendPointer(0.0, 0.0, btnMask, 0.0)
                        sendPointer(0.0, 0.0, 0, 0.0)
                    } else if (maxPointers >= 3) {
                        // 三指轻扫触发 Alt+Tab 快捷切窗
                        sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", 226).put("down", true).put("modifiers", 0).put("mapping", "smart"))
                        sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", 43).put("down", true).put("modifiers", 0).put("mapping", "smart"))
                        sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", 43).put("down", false).put("modifiers", 0).put("mapping", "smart"))
                        sendFrame(JSONObject().put("type", "INPUT_KEY").put("usage", 226).put("down", false).put("modifiers", 0).put("mapping", "smart"))
                    }
                }
            }
            return true
        }
    }
}
