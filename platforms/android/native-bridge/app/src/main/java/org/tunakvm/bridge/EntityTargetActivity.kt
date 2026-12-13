package org.tunakvm.bridge

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.Gravity
import android.view.WindowManager
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer

/**
 * 模式 4：独立实体设备模式（电脑键鼠跨屏控制安卓平板/手机）
 * - 连接已配对电脑后，电脑可在拓扑画布中将本平板放置在左/右/上/下边缘
 * - 鼠标滑过边缘进入平板后，实时在本机渲染悬浮光标并注入点击/拖拽/滚轮/返回
 * - 支持双向剪贴板同步，电脑按 Ctrl+Alt+F12 随时收回控制权
 */
class EntityTargetActivity : Activity(), NativeBridge.Callback {
    private lateinit var statusText: TextView
    private lateinit var serviceBadge: TextView
    private lateinit var cursorDebug: TextView
    private var client = 0L
    private var networkCallback: android.net.ConnectivityManager.NetworkCallback? = null
    private var hostAlias = ""
    private var hostAddress = ""
    private var hostCert = ""
    private var eventCount = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        DisplayPeer.close()
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "电脑主机" }
        hostAddress = intent.getStringExtra("host_address").orEmpty()
        hostCert = intent.getStringExtra("host_cert").orEmpty()

        setContentView(buildUi())
        connectHost()
    }

    override fun onResume() {
        super.onResume()
        refreshServiceStatus()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()
    private fun rounded(fill: Int, stroke: Int = Color.TRANSPARENT, r: Int = 12): GradientDrawable =
        GradientDrawable().apply {
            setColor(fill)
            cornerRadius = dp(r).toFloat()
            if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
        }

    private fun buildUi(): ScrollView {
        val scroll = ScrollView(this).apply {
            setBackgroundColor(Color.parseColor("#0F172A"))
            isFillViewport = true
        }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(24), dp(20), dp(24))
        }
        scroll.addView(root)

        root.addView(TextView(this).apply {
            text = "独立实体设备模式（电脑键鼠控本机）"
            textSize = 20f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(Color.WHITE)
        })
        root.addView(TextView(this).apply {
            text = "电脑端将本平板摆放到屏幕边缘后，鼠标滑过蓝线即可直接控制本机，按 Ctrl+Alt+F12 随时收回。"
            textSize = 13f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(0, dp(6), 0, dp(16))
        })

        statusText = TextView(this).apply {
            text = "正在连接 $hostAlias ($hostAddress)…"
            textSize = 13f
            setTextColor(Color.parseColor("#BFDBFE"))
            background = rounded(Color.parseColor("#1E293B"), Color.parseColor("#334155"))
            setPadding(dp(14), dp(12), dp(14), dp(12))
        }
        root.addView(statusText, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(12) })

        serviceBadge = TextView(this).apply {
            textSize = 13f
            setPadding(dp(14), dp(12), dp(14), dp(12))
        }
        root.addView(serviceBadge, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(10) })

        val openAccBtn = Button(this).apply {
            text = "前往系统设置开启「TunaKVM 无障碍键鼠服务」"
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#2563EB"), r = 10)
            setOnClickListener {
                runCatching { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
            }
        }
        root.addView(openAccBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, dp(44)
        ).apply { bottomMargin = dp(14) })

        cursorDebug = TextView(this).apply {
            text = "等待电脑鼠标滑入本机…（开启无障碍服务后可切回桌面或任意 App，后台常驻生效）"
            textSize = 12f
            setTextColor(Color.parseColor("#CBD5E1"))
            background = rounded(Color.parseColor("#1E293B"), Color.parseColor("#334155"))
            setPadding(dp(14), dp(12), dp(14), dp(12))
        }
        root.addView(cursorDebug, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(16) })

        val exitBtn = Button(this).apply {
            text = "断开连接并退出实体设备模式"
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = rounded(Color.parseColor("#DC2626"), r = 10)
            setOnClickListener {
                disconnectAndFinish()
            }
        }
        root.addView(exitBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, dp(44)
        ))

        refreshServiceStatus()
        return scroll
    }

    private fun refreshServiceStatus() {
        val active = TunaKvmAccessibilityService.isRunning()
        if (active) {
            serviceBadge.text = "✅ 无障碍键鼠注入与悬浮光标服务已就绪（可后台切至任意 App 使用）"
            serviceBadge.setTextColor(Color.parseColor("#A7F3D0"))
            serviceBadge.background = rounded(Color.parseColor("#064E3B"), Color.parseColor("#10B981"))
        } else {
            serviceBadge.text = "⚠️ 尚未开启「TunaKVM 无障碍键鼠服务」，请点击下方按钮开启后即可接收电脑鼠标点击与滚动"
            serviceBadge.setTextColor(Color.parseColor("#FDE68A"))
            serviceBadge.background = rounded(Color.parseColor("#451A03"), Color.parseColor("#F59E0B"))
        }
    }

    private fun connectHost() {
        if (hostAddress.isEmpty() || hostCert.isEmpty()) return
        val w = resources.displayMetrics.widthPixels.coerceIn(640, 3840)
        val h = resources.displayMetrics.heightPixels.coerceIn(480, 2160)
        val cfg = JSONObject()
            .put("identity_dir", HostStore.identityDir(this).absolutePath)
            .put("peer_certificate", hostCert)
            .put("address", hostAddress)
            .put("alternatives", HostStore.alternatives(this, hostCert))
            .put("codecs", JSONArray().put("h264"))
            .put("width", w)
            .put("height", h)
            .put("auto_exit_secs", 0)
            .put("receive_input_only", true)
        runCatching {
            client = NativeBridge.connect(cfg.toString(), this)
            networkCallback = NetworkDiscoveryHelper.registerNetworkCallback(this) {
                if (client != 0L) NativeBridge.reconnectNow(client)
            }
        }.onFailure { err ->
            statusText.text = "连接启动失败：${err.message}"
        }
    }

    private fun disconnectAndFinish() {
        TunaKvmAccessibilityService.instance?.hideCursor()
        NetworkDiscoveryHelper.unregisterNetworkCallback(this, networkCallback)
        networkCallback = null
        if (client != 0L) {
            NativeBridge.disconnect(client)
            client = 0L
        }
        TunaKvmForegroundService.stop(this)
        finish()
    }

    override fun onDestroy() {
        TunaKvmAccessibilityService.instance?.hideCursor()
        NetworkDiscoveryHelper.unregisterNetworkCallback(this, networkCallback)
        networkCallback = null
        if (client != 0L) {
            NativeBridge.disconnect(client)
            client = 0L
        }
        TunaKvmForegroundService.stop(this)
        super.onDestroy()
    }

    override fun onData(mime: String, bytes: ByteArray) {
        if (mime == "text/plain") {
            Handler(Looper.getMainLooper()).post {
                runCatching {
                    (getSystemService(CLIPBOARD_SERVICE) as ClipboardManager)
                        .setPrimaryClip(ClipData.newPlainText("TunaKVM", bytes.toString(Charsets.UTF_8)))
                }
            }
        }
    }

    private val inputHandler = Handler(Looper.getMainLooper())

    override fun onState(json: String) {
        inputHandler.post {
            if (!isDestroyed && !isFinishing) consumeState(json)
        }
    }

    private var activeEpoch = -1L
    private var lastSequence = -1L
    private fun consumeState(json: String) {
        val state = runCatching { JSONObject(json) }.getOrNull() ?: return
        val svc = TunaKvmAccessibilityService.instance
        if (state.optString("state") in listOf("disconnected", "stopped")) activeEpoch = -1L

        when (state.optString("event")) {
            "remote.input" -> {
                val seq = state.optLong("seq", -1L)
                if (activeEpoch < 0 || state.optLong("epoch", -1L) != activeEpoch || seq <= lastSequence) return
                lastSequence = seq
                val pkt = state.optJSONObject("packet") ?: return
                eventCount++
                svc?.acceptPacket(pkt)
                if (eventCount % 15L == 0L) {
                    Handler(Looper.getMainLooper()).post {
                        cursorDebug.text = "电脑控制中 · 光标 (${svc?.cursorX?.toInt() ?: 0}, ${svc?.cursorY?.toInt() ?: 0}) · 已接收 $eventCount 条输入事件"
                    }
                }
                return
            }
            "remote.control" -> {
                val payload = state.optJSONObject("payload") ?: return
                when (payload.optString("type")) {
                    "focus" -> {
                        val active = payload.optBoolean("active", false)
                        activeEpoch = if (active) payload.optLong("epoch", -1L) else -1L
                        lastSequence = -1L
                        if (active) svc?.showCursor() else svc?.hideCursor()
                        Handler(Looper.getMainLooper()).post {
                            cursorDebug.text = if (active) "电脑键鼠已切入本机！" else "控制权已返回电脑（待机中）"
                        }
                    }
                    "key" -> if (activeEpoch >= 0 && payload.optLong("epoch") == activeEpoch) payload.optJSONObject("packet")?.let { svc?.acceptPacket(it) }
                    "place" -> {
                        if (activeEpoch < 0 || payload.optLong("epoch") != activeEpoch) return
                        svc?.placeAt(payload.optInt("x", 400).toFloat(), payload.optInt("y", 400).toFloat())
                    }
                }
                return
            }
            "input.released" -> {
                activeEpoch = -1L
                svc?.hideCursor()
            }
        }

        Handler(Looper.getMainLooper()).post {
            when (state.optString("state")) {
                "connecting" -> statusText.text = "正在连接 $hostAlias…"
                "connected" -> statusText.text = "已连接 $hostAlias（独立实体设备就绪，等待电脑鼠标滑入）"
                "disconnected" -> {
                    svc?.hideCursor()
                    val err = state.optString("error")
                    statusText.text = if (err.isNotBlank()) "断开重连中 · $err" else "连接中断，正在自动重连…"
                }
                "stopped" -> {
                    svc?.hideCursor()
                    statusText.text = "已停止连接"
                }
            }
        }
    }

    override fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long) {
        NativeBridge.releaseFrame(token)
    }
}
