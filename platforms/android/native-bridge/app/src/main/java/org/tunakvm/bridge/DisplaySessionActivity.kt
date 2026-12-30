package org.tunakvm.bridge

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.media.*
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.*
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer

/**
 * 远程桌面 / 无线扩展屏 / 数位屏会话页：
 * - 右侧半透明深色悬浮抽屉（#E81D2028、圆角分组卡片 #2B2F3A、单一主蓝 #2563EB、完整 5 个二级子页）
 * - 远程画面底部中央悬浮半透明圆形鼠标左键 / 右键按钮（支持按下、按住拖动与释放）
 * - 默认彻底隐藏左侧笔工具栏，仅保留极小悬浮展开角标，不遮挡画布
 */
class DisplaySessionActivity : Activity(), SurfaceHolder.Callback, NativeBridge.Callback {
    private enum class InputMode { TOUCH, TRACKPAD, STYLUS }
    private enum class DrawerPage { ROOT, DISPLAY, SECURITY, PERIPHERALS, MORE, SHORTCUTS }

    private lateinit var rootContainer: FrameLayout
    private lateinit var surface: DisplayInputSurface
    private lateinit var overlayBar: LinearLayout
    private lateinit var waitingOverlay: LinearLayout
    private lateinit var waitingStatus: TextView
    private lateinit var stylusToolbar: LinearLayout
    private lateinit var stylusHandleBtn: TextView
    private lateinit var mouseButtonsRow: LinearLayout
    private lateinit var drawerBackdrop: View
    private lateinit var drawerPanel: FrameLayout
    private lateinit var drawerContentHost: LinearLayout
    private lateinit var statusLabel: TextView
    private lateinit var modeBtn: Button
    private lateinit var micQuickBtn: Button
    private lateinit var drawerTriggerBtn: Button

    private var client = 0L
    private var networkCallback: android.net.ConnectivityManager.NetworkCallback? = null
    private var decoder: MediaCodec? = null
    private var decoderMime: String? = null
    private var streamWidth = 1920
    private var streamHeight = 1080
    private var hostAddress = ""
    private var hostCert = ""
    private var hostAlias = ""
    private var penId = -1
    private var allowFinger = false
    private var fingerHeld = false
    private var pressureGamma = 1.0
    private var mouseSensitivity = 1.4
    private var minPressure = 0.02f
    private var workspaceType = "mirror"
    private var inputMode = InputMode.TRACKPAD
    private var connected = false
    private var tabletOnlyBlackMode = false

    // 远控抽屉与交互状态
    private var drawerOpen = false
    private var drawerPage = DrawerPage.ROOT
    @Volatile private var audioReceive = true
    private var viewOnlyMode = false
    private var keyMappingEnabled = true
    private var showMouseButtons = true
    private var activeMouseButtonsMask = 0

    // 显示子页状态
    private var targetFps = 60
    private var qualityMode = "preset" // preset | custom
    private var qualityPreset = "hd"   // auto | hd | uhd | lossless
    private var customBitrateMbps = 14
    private var virtualSuperDisplay = false
    private var superDisplayWidth = 1920
    private var superDisplayHeight = 1080
    private var displayScalePercent = 100
    private var antiOcclusionEnabled = false

    // 安全子页状态
    private var lockHostOnExit = false
    private var muteHostWhileControlling = false
    private var restoreHostAudioOnExit = true
    private var privacyScreenEnabled = false
    private var clipboardSyncEnabled = true

    // 外设子页状态
    private var micShareEnabled = false
    private var showMicInTopBar = false

    @Volatile private var videoAllowed = true
    @Volatile private var videoSession = 0L
    private val codecLock = Any()
    private val output = TouchpadAudio()
    private var rendered = 0L
    private var dropped = 0L

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun roundedBg(fillHex: String, radiusDp: Int, strokeHex: String? = null, strokeDp: Int = 1): GradientDrawable {
        return GradientDrawable().apply {
            setColor(Color.parseColor(fillHex))
            cornerRadius = dp(radiusDp).toFloat()
            if (strokeHex != null) {
                setStroke(dp(strokeDp), Color.parseColor(strokeHex))
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "远程主机" }
        hostAddress = intent.getStringExtra("host_address").orEmpty()
        hostCert = intent.getStringExtra("host_cert").orEmpty()
        superDisplayWidth = resources.displayMetrics.widthPixels.coerceIn(640,2560)
        superDisplayHeight = resources.displayMetrics.heightPixels.coerceIn(480,1600)
        workspaceType = intent.getStringExtra("initial_mode").orEmpty().ifBlank { "mirror" }
        tabletOnlyBlackMode = workspaceType == "pad"
        virtualSuperDisplay = workspaceType == "extend"
        inputMode = when (workspaceType) {
            "pad", "stylus" -> InputMode.STYLUS
            else -> InputMode.TRACKPAD
        }

        rootContainer = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }

        surface = DisplayInputSurface()
        surface.holder.addCallback(this)
        rootContainer.addView(surface, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))

        // 待推流引导遮罩层
        waitingOverlay = buildWaitingOverlay()
        rootContainer.addView(waitingOverlay, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))

        // 左侧笔工具栏：默认彻底隐藏 (View.GONE)，绝不长期遮挡画布
        stylusToolbar = buildStylusToolbar()
        stylusToolbar.visibility = View.GONE
        rootContainer.addView(stylusToolbar, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.START or Gravity.CENTER_VERTICAL
        ).apply { marginStart = dp(10) })

        // 极小悬浮展开角标（仅在数位笔模式且工具栏隐藏时可见）
        stylusHandleBtn = TextView(this).apply {
            text = "✎"
            textSize = 13f
            gravity = Gravity.CENTER
            setTextColor(Color.parseColor("#E2E8F0"))
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#991D2028"))
                cornerRadii = floatArrayOf(0f, 0f, dp(12).toFloat(), dp(12).toFloat(), dp(12).toFloat(), dp(12).toFloat(), 0f, 0f)
                setStroke(dp(1), Color.parseColor("#33FFFFFF"))
            }
            setOnClickListener {
                stylusToolbar.visibility = if (stylusToolbar.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            }
        }
        rootContainer.addView(stylusHandleBtn, FrameLayout.LayoutParams(dp(26), dp(52), Gravity.START or Gravity.CENTER_VERTICAL))

        // 远程画面底部中央悬浮的两个半透明圆形鼠标左键 / 右键按钮
        mouseButtonsRow = buildFloatingMouseButtons()
        rootContainer.addView(mouseButtonsRow, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
        ).apply { bottomMargin = dp(24) })

        // 顶部精简状态栏
        overlayBar = buildOverlayBar()
        rootContainer.addView(overlayBar, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.TOP
        ))

        // 顶部右侧悬浮抽屉唤醒按钮
        drawerTriggerBtn = Button(this).apply {
            text = "☰"
            textSize = 14f
            setTextColor(Color.WHITE)
            background = roundedBg("#B81D2028", 12, "#33FFFFFF", 1)
            setPadding(0, 0, 0, 0)
            setOnClickListener { toggleDrawer() }
        }
        rootContainer.addView(drawerTriggerBtn, FrameLayout.LayoutParams(dp(44), dp(38), Gravity.TOP or Gravity.END).apply {
            topMargin = dp(8)
            marginEnd = dp(10)
        })

        // 右侧半透明深色悬浮抽屉 + 背景点击关闭层
        drawerBackdrop = View(this).apply {
            setBackgroundColor(Color.parseColor("#44000000"))
            visibility = View.GONE
            setOnClickListener { closeDrawer() }
        }
        rootContainer.addView(drawerBackdrop, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))

        drawerPanel = buildRightFloatingDrawer()
        drawerPanel.visibility = View.GONE
        val drawerWidth = (resources.displayMetrics.widthPixels * 0.42f).toInt().coerceIn(dp(296), dp(360))
        rootContainer.addView(drawerPanel, FrameLayout.LayoutParams(
            drawerWidth,
            FrameLayout.LayoutParams.MATCH_PARENT,
            Gravity.END
        ))

        setContentView(rootContainer)
        syncUiVisibility()
    }

    private fun buildOverlayBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.parseColor("#B814171F"))
            setPadding(dp(14), dp(8), dp(62), dp(8))
        }
        statusLabel = TextView(this).apply {
            text = "正在连接 $hostAlias…"
            setTextColor(Color.parseColor("#F1F5F9"))
            textSize = 12f
            maxLines = 1
        }
        modeBtn = makeBarBtn(inputModeLabel()) {
            resetPointers()
            inputMode = when (inputMode) {
                InputMode.TRACKPAD -> InputMode.TOUCH
                InputMode.TOUCH -> InputMode.STYLUS
                InputMode.STYLUS -> InputMode.TRACKPAD
            }
            stylusToolbar.visibility = View.GONE
            syncUiVisibility()
            if (drawerOpen && drawerPage == DrawerPage.ROOT) renderDrawerPage()
        }
        val kbBtn = makeBarBtn("键盘") {
            surface.requestFocus()
            val imm = getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager
            imm.showSoftInput(surface, InputMethodManager.SHOW_IMPLICIT)
        }
        micQuickBtn = makeBarBtn("麦克风") {
            micShareEnabled = !micShareEnabled
            applyAudioState()
            syncUiVisibility()
            if (drawerOpen && drawerPage == DrawerPage.PERIPHERALS) renderDrawerPage()
        }
        val settingsBtn = makeBarBtn("控制面板") {
            openDrawer(DrawerPage.ROOT)
        }
        bar.addView(statusLabel, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        bar.addView(modeBtn)
        bar.addView(micQuickBtn)
        bar.addView(kbBtn)
        bar.addView(settingsBtn)
        return bar
    }

    private fun makeBarBtn(label: String, onClick: () -> Unit): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            textSize = 11f
            setTextColor(Color.parseColor("#F1F5F9"))
            background = roundedBg("#CC2B2F3A", 10, "#22FFFFFF", 1)
            setPadding(dp(10), dp(4), dp(10), dp(4))
            minHeight = dp(32)
            minimumHeight = dp(32)
            minWidth = 0
            minimumWidth = 0
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(32)
            ).apply { marginStart = dp(6) }
            setOnClickListener { onClick() }
        }
    }

    private fun inputModeLabel(): String = when (inputMode) {
        InputMode.TOUCH -> "屏幕触控"
        InputMode.TRACKPAD -> "鼠标指针"
        InputMode.STYLUS -> "手写笔"
    }

    private fun syncUiVisibility() {
        modeBtn.text = inputModeLabel()
        micQuickBtn.visibility = if (showMicInTopBar) View.VISIBLE else View.GONE
        micQuickBtn.background = roundedBg(if (micShareEnabled) "#2563EB" else "#CC2B2F3A", 10)
        // 仅在鼠标指针模式 + 显示鼠标按键开启 + 非仅观看模式下显示底部悬浮左右键
        val showMouse = inputMode == InputMode.TRACKPAD && showMouseButtons && !viewOnlyMode
        mouseButtonsRow.visibility = if (showMouse) View.VISIBLE else View.GONE
        // 左侧角标仅在手写笔模式下显示，工具栏默认彻底隐藏
        stylusHandleBtn.visibility = if (inputMode == InputMode.STYLUS) View.VISIBLE else View.GONE
        if (inputMode != InputMode.STYLUS) {
            stylusToolbar.visibility = View.GONE
        }
        applyDisplayTransform()
    }

    private fun applyDisplayTransform() {
        val scale = (displayScalePercent / 100f).coerceIn(1.0f, 2.0f)
        surface.scaleX = scale
        surface.scaleY = scale
        val lp = surface.layoutParams as? FrameLayout.LayoutParams ?: return
        val topPad = if (antiOcclusionEnabled) dp(48) else 0
        if (lp.topMargin != topPad) {
            lp.topMargin = topPad
            surface.layoutParams = lp
        }
    }

    // ========= 远程画面底部中央悬浮的两个半透明圆形鼠标左键 / 右键按钮 =========
    private fun buildFloatingMouseButtons(): LinearLayout {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        val leftBtn = FloatingMouseCircleButton(isLeft = true)
        val rightBtn = FloatingMouseCircleButton(isLeft = false)
        val size = dp(64)
        row.addView(leftBtn, LinearLayout.LayoutParams(size, size).apply { marginEnd = dp(28) })
        row.addView(rightBtn, LinearLayout.LayoutParams(size, size))
        return row
    }

    private inner class FloatingMouseCircleButton(private val isLeft: Boolean) : View(this@DisplaySessionActivity) {
        private var pressedDown = false
        private var lastDragX = 0f
        private var lastDragY = 0f
        private val bit = if (isLeft) 1 else 2

        private val circlePaint = Paint(Paint.ANTI_ALIAS_FLAG)
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = dp(1).toFloat()
        }
        private val mouseBodyPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = dp(2).toFloat()
            color = Color.parseColor("#E2E8F0")
        }
        private val mouseFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
        }
        private val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            textSize = dp(10).toFloat()
            textAlign = Paint.Align.CENTER
            isFakeBoldText = true
        }

        override fun onDraw(canvas: Canvas) {
            val cx = width / 2f
            val cy = height / 2f
            val r = (minOf(width, height) / 2f) - dp(2)

            circlePaint.color = if (pressedDown) Color.parseColor("#D92563EB") else Color.parseColor("#A61D2028")
            strokePaint.color = if (pressedDown) Color.parseColor("#93C5FD") else Color.parseColor("#4DFFFFFF")
            canvas.drawCircle(cx, cy, r, circlePaint)
            canvas.drawCircle(cx, cy, r, strokePaint)

            // 绘制清晰鼠标图标，高亮左键或右键区域
            val mw = dp(20).toFloat()
            val mh = dp(26).toFloat()
            val left = cx - mw / 2f
            val top = cy - mh / 2f - dp(5)
            val rect = RectF(left, top, left + mw, top + mh)

            // 高亮对应半区按键
            mouseFillPaint.color = if (pressedDown) Color.WHITE else Color.parseColor("#3B82F6")
            val halfRect = if (isLeft) {
                RectF(left + dp(1), top + dp(1), cx, top + mh * 0.48f)
            } else {
                RectF(cx, top + dp(1), left + mw - dp(1), top + mh * 0.48f)
            }
            canvas.save()
            val clipPath = Path().apply { addRoundRect(rect, dp(9).toFloat(), dp(9).toFloat(), Path.Direction.CW) }
            canvas.clipPath(clipPath)
            canvas.drawRect(halfRect, mouseFillPaint)
            canvas.restore()

            // 鼠标外框与分界线
            canvas.drawRoundRect(rect, dp(9).toFloat(), dp(9).toFloat(), mouseBodyPaint)
            canvas.drawLine(cx, top, cx, top + mh * 0.48f, mouseBodyPaint)
            canvas.drawLine(left, top + mh * 0.48f, left + mw, top + mh * 0.48f, mouseBodyPaint)

            canvas.drawText(if (isLeft) "左键" else "右键", cx, cy + dp(20), textPaint)
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            if (viewOnlyMode) return true
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressedDown = true
                    lastDragX = event.rawX
                    lastDragY = event.rawY
                    activeMouseButtonsMask = activeMouseButtonsMask or bit
                    sendPointerDelta(0.0, 0.0, activeMouseButtonsMask)
                    invalidate()
                    return true
                }
                MotionEvent.ACTION_MOVE -> {
                    // 支持按住鼠标左/右键的同时拖动指针（拖拽选区、拖窗口）
                    val dx = (event.rawX - lastDragX).toDouble() * mouseSensitivity
                    val dy = (event.rawY - lastDragY).toDouble() * mouseSensitivity
                    lastDragX = event.rawX
                    lastDragY = event.rawY
                    if (dx != 0.0 || dy != 0.0) {
                        sendPointerDelta(dx, dy, activeMouseButtonsMask)
                    }
                    return true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    pressedDown = false
                    activeMouseButtonsMask = activeMouseButtonsMask and bit.inv()
                    sendPointerDelta(0.0, 0.0, activeMouseButtonsMask)
                    invalidate()
                    return true
                }
            }
            return super.onTouchEvent(event)
        }
    }

    private fun sendPointerDelta(dx: Double, dy: Double, buttons: Int, wheelY: Double = 0.0) {
        send(
            JSONObject()
                .put("type", "INPUT_POINTER")
                .put("dx", dx)
                .put("dy", dy)
                .put("buttons", buttons)
                .put("wheel", JSONArray().put(0.0).put(wheelY))
        )
    }

    // ========= 右侧半透明深色悬浮抽屉 =========
    private fun buildRightFloatingDrawer(): FrameLayout {
        val container = FrameLayout(this).apply {
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#E81D2028"))
                setStroke(dp(1), Color.parseColor("#2A3040"))
            }
            isClickable = true
            isFocusable = true
        }
        val scroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
        }
        drawerContentHost = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(16), dp(14), dp(24))
        }
        scroll.addView(drawerContentHost, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.WRAP_CONTENT
        ))
        container.addView(scroll, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))
        return container
    }

    private fun toggleDrawer() {
        if (drawerOpen) closeDrawer() else openDrawer(DrawerPage.ROOT)
    }

    private fun openDrawer(page: DrawerPage) {
        drawerPage = page
        drawerOpen = true
        drawerBackdrop.visibility = View.VISIBLE
        drawerPanel.visibility = View.VISIBLE
        renderDrawerPage()
    }

    private fun closeDrawer() {
        drawerOpen = false
        drawerBackdrop.visibility = View.GONE
        drawerPanel.visibility = View.GONE
    }

    private fun renderDrawerPage() {
        drawerContentHost.removeAllViews()
        when (drawerPage) {
            DrawerPage.ROOT -> renderDrawerRoot()
            DrawerPage.DISPLAY -> renderDisplaySubPage()
            DrawerPage.SECURITY -> renderSecuritySubPage()
            DrawerPage.PERIPHERALS -> renderPeripheralsSubPage()
            DrawerPage.MORE -> renderMoreSubPage()
            DrawerPage.SHORTCUTS -> renderShortcutsSubPage()
        }
    }

    private fun addDrawerSubHeader(title: String) {
        val header = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(12))
        }
        val backBtn = TextView(this).apply {
            text = "‹"
            textSize = 22f
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            background = roundedBg("#2B2F3A", 10)
            setOnClickListener {
                drawerPage = DrawerPage.ROOT
                renderDrawerPage()
            }
        }
        val titleView = TextView(this).apply {
            text = title
            textSize = 15f
            setTextColor(Color.WHITE)
            paint.isFakeBoldText = true
            setPadding(dp(10), 0, 0, 0)
        }
        val closeBtn = TextView(this).apply {
            text = "✕"
            textSize = 14f
            setTextColor(Color.parseColor("#94A3B8"))
            gravity = Gravity.CENTER
            setOnClickListener { closeDrawer() }
        }
        header.addView(backBtn, LinearLayout.LayoutParams(dp(34), dp(34)))
        header.addView(titleView, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        header.addView(closeBtn, LinearLayout.LayoutParams(dp(32), dp(32)))
        drawerContentHost.addView(header)
    }

    private fun makeDrawerCard(): LinearLayout {
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#2B2F3A", 14, "#363B48", 1)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(10) }
        }
    }

    private fun addDivider(parent: LinearLayout) {
        parent.addView(View(this).apply {
            setBackgroundColor(Color.parseColor("#1FFFFFFF"))
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)).apply {
                topMargin = dp(6)
                bottomMargin = dp(6)
            }
        })
    }

    private fun addSectionCaption(title: String) {
        drawerContentHost.addView(TextView(this).apply {
            text = title
            textSize = 11f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(4), dp(2), 0, dp(6))
        })
    }

    private fun addSwitchRow(parent: LinearLayout, title: String, subtitle: String? = null, checked: Boolean, onToggle: (Boolean) -> Unit) {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), dp(6), dp(2), dp(6))
        }
        val textCol = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        textCol.addView(TextView(this).apply {
            text = title
            textSize = 13f
            setTextColor(Color.parseColor("#F1F5F9"))
        })
        if (!subtitle.isNullOrBlank()) {
            textCol.addView(TextView(this).apply {
                text = subtitle
                textSize = 10.5f
                setTextColor(Color.parseColor("#94A3B8"))
                setPadding(0, dp(2), 0, 0)
            })
        }
        val sw = Switch(this).apply {
            isChecked = checked
            setOnCheckedChangeListener { _, isChecked -> onToggle(isChecked) }
        }
        row.addView(textCol, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(sw)
        parent.addView(row)
    }

    private fun addMenuNavRow(parent: LinearLayout, title: String, valueHint: String, onClick: () -> Unit) {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), dp(10), dp(2), dp(10))
            setOnClickListener { onClick() }
        }
        row.addView(TextView(this).apply {
            text = title
            textSize = 13.5f
            setTextColor(Color.parseColor("#F8FAFC"))
        }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        if (valueHint.isNotBlank()) {
            row.addView(TextView(this).apply {
                text = valueHint
                textSize = 11.5f
                setTextColor(Color.parseColor("#94A3B8"))
                setPadding(0, 0, dp(6), 0)
            })
        }
        row.addView(TextView(this).apply {
            text = ">"
            textSize = 15f
            setTextColor(Color.parseColor("#94A3B8"))
        })
        parent.addView(row)
    }

    private fun <T> addSegmentedRow(
        parent: LinearLayout,
        options: List<Pair<T, String>>,
        selected: T,
        onSelect: (T) -> Unit
    ) {
        val seg = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            background = roundedBg("#1E222B", 10)
            setPadding(dp(3), dp(3), dp(3), dp(3))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                topMargin = dp(4)
                bottomMargin = dp(4)
            }
        }
        options.forEach { (value, label) ->
            val active = value == selected
            val btn = TextView(this).apply {
                text = label
                textSize = 12f
                gravity = Gravity.CENTER
                setTextColor(if (active) Color.WHITE else Color.parseColor("#CBD5E1"))
                paint.isFakeBoldText = active
                background = if (active) roundedBg("#2563EB", 8) else null
                setPadding(dp(6), dp(8), dp(6), dp(8))
                setOnClickListener { onSelect(value) }
            }
            seg.addView(btn, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        }
        parent.addView(seg)
    }

    // --- 抽屉主页面 ---
    private fun renderDrawerRoot() {
        // 头部主机名 + 关闭按钮
        val topRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), 0, dp(2), dp(12))
        }
        topRow.addView(TextView(this).apply {
            text = "$hostAlias · 远控面板"
            textSize = 14f
            setTextColor(Color.WHITE)
            paint.isFakeBoldText = true
        }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        topRow.addView(TextView(this).apply {
            text = "✕"
            textSize = 15f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(8), dp(4), dp(4), dp(4))
            setOnClickListener { closeDrawer() }
        })
        drawerContentHost.addView(topRow)

        // 顶部 4 个大圆角图标块：退出远控 / 旋转屏幕 / 声音 / 仅观看
        val quickRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(12) }
        }
        fun addQuickTile(icon: String, label: String, active: Boolean, danger: Boolean = false, onClick: () -> Unit) {
            val fill = when {
                active -> "#2563EB"
                danger -> "#3A262B"
                else -> "#2B2F3A"
            }
            val tile = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                background = roundedBg(fill, 14, if (active) "#60A5FA" else "#363B48", 1)
                setPadding(dp(4), dp(11), dp(4), dp(11))
                setOnClickListener { onClick() }
            }
            tile.addView(TextView(this).apply {
                text = icon
                textSize = 17f
                gravity = Gravity.CENTER
                setTextColor(if (danger) Color.parseColor("#F87171") else Color.WHITE)
            })
            tile.addView(TextView(this).apply {
                text = label
                textSize = 10.5f
                gravity = Gravity.CENTER
                setTextColor(if (active) Color.WHITE else Color.parseColor("#CBD5E1"))
                setPadding(0, dp(4), 0, 0)
            })
            quickRow.addView(tile, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginEnd = dp(6)
            })
        }
        addQuickTile("⏻", "退出远控", active = false, danger = true) { exitRemoteSession() }
        addQuickTile("⟳", "旋转屏幕", active = false) { toggleScreenOrientation() }
        addQuickTile(if (audioReceive) "🔊" else "🔇", "声音", active = audioReceive) {
            audioReceive = !audioReceive
            if (!audioReceive) output.silence()
            applyAudioState()
            renderDrawerPage()
        }
        addQuickTile("👁", "仅观看", active = viewOnlyMode) {
            viewOnlyMode = !viewOnlyMode
            if (viewOnlyMode) resetPointers()
            syncUiVisibility()
            renderDrawerPage()
        }
        drawerContentHost.addView(quickRow)

        // 「操作」区块
        addSectionCaption("操作")
        val opCard = makeDrawerCard()
        addSwitchRow(opCard, "启用按键映射", "支持快捷键与触控映射透传", keyMappingEnabled) {
            keyMappingEnabled = it
        }
        addDivider(opCard)
        opCard.addView(TextView(this).apply {
            text = "交互方式"
            textSize = 12f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(2), dp(2), 0, dp(4))
        })
        addSegmentedRow(
            opCard,
            listOf(InputMode.TOUCH to "屏幕触控", InputMode.TRACKPAD to "鼠标指针"),
            if (inputMode == InputMode.TOUCH) InputMode.TOUCH else InputMode.TRACKPAD
        ) { next ->
            resetPointers()
            inputMode = next
            syncUiVisibility()
            renderDrawerPage()
        }
        addDivider(opCard)
        addSwitchRow(opCard, "显示鼠标按键", "鼠标指针模式下在底部中央悬浮左右键", showMouseButtons) {
            showMouseButtons = it
            syncUiVisibility()
        }
        drawerContentHost.addView(opCard)

        // 5 个可点击进入完整二级子页的菜单项
        addSectionCaption("功能与系统")
        val menuCard = makeDrawerCard()
        val presetName = when (qualityPreset) {
            "auto" -> "自动"
            "hd" -> "高清 8M"
            "uhd" -> "超清 14M"
            else -> "高码率 30M"
        }
        addMenuNavRow(menuCard, "显示", "${targetFps}帧 · ${if (qualityMode == "preset") presetName else "${customBitrateMbps}M"}") {
            drawerPage = DrawerPage.DISPLAY
            renderDrawerPage()
        }
        addDivider(menuCard)
        addMenuNavRow(menuCard, "安全", if (privacyScreenEnabled) "隐私屏开" else "已保护") {
            drawerPage = DrawerPage.SECURITY
            renderDrawerPage()
        }
        addDivider(menuCard)
        addMenuNavRow(menuCard, "外设", if (micShareEnabled) "麦克风开" else "键鼠就绪") {
            drawerPage = DrawerPage.PERIPHERALS
            renderDrawerPage()
        }
        addDivider(menuCard)
        addMenuNavRow(menuCard, "更多", "数位笔 / 批注") {
            drawerPage = DrawerPage.MORE
            renderDrawerPage()
        }
        addDivider(menuCard)
        addMenuNavRow(menuCard, "系统快捷操作", "组合键") {
            drawerPage = DrawerPage.SHORTCUTS
            renderDrawerPage()
        }
        drawerContentHost.addView(menuCard)
    }

    // --- 二级子页 1：显示 ---
    private fun renderDisplaySubPage() {
        addDrawerSubHeader("显示")

        addSectionCaption("帧率上限")
        val fpsCard = makeDrawerCard()
        addSegmentedRow(
            fpsCard,
            listOf(30 to "30 帧", 60 to "60 帧", 90 to "90 帧", 144 to "144 帧"),
            targetFps
        ) { fps ->
            targetFps = fps
            applyDisplayStreamRequest()
            renderDrawerPage()
        }
        drawerContentHost.addView(fpsCard)

        addSectionCaption("画质与码率")
        val qualityCard = makeDrawerCard()
        addSegmentedRow(
            qualityCard,
            listOf("preset" to "预设画质", "custom" to "自定义码率"),
            qualityMode
        ) { m ->
            qualityMode = m
            renderDrawerPage()
        }
        if (qualityMode == "preset") {
            val presets = listOf(
                Triple("auto", "自动", "按主机编码器与分辨率设置"),
                Triple("hd", "高清 8M", "8 Mbps · 约 3.6 GB/小时"),
                Triple("uhd", "超清 14M", "14 Mbps · 约 6.3 GB/小时"),
                Triple("lossless", "原画 30M", "30 Mbps · 约 13.5 GB/小时")
            )
            presets.forEachIndexed { idx, (key, name, est) ->
                if (idx > 0) addDivider(qualityCard)
                val active = qualityPreset == key
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(dp(4), dp(8), dp(4), dp(8))
                    setOnClickListener {
                        qualityPreset = key
                        applyDisplayStreamRequest()
                        renderDrawerPage()
                    }
                }
                val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
                col.addView(TextView(this).apply {
                    text = name
                    textSize = 13f
                    setTextColor(if (active) Color.parseColor("#60A5FA") else Color.WHITE)
                    paint.isFakeBoldText = active
                })
                col.addView(TextView(this).apply {
                    text = est
                    textSize = 10.5f
                    setTextColor(Color.parseColor("#94A3B8"))
                })
                row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                row.addView(TextView(this).apply {
                    text = if (active) "●" else "○"
                    textSize = 14f
                    setTextColor(if (active) Color.parseColor("#2563EB") else Color.parseColor("#64748B"))
                })
                qualityCard.addView(row)
            }
        } else {
            val bitrateLabel = TextView(this).apply {
                val gbPerHr = customBitrateMbps * 0.45
                text = "自定义目标码率：${customBitrateMbps} Mbps（预估流量约 ${String.format("%.1f", gbPerHr)} GB/小时）"
                textSize = 12f
                setTextColor(Color.parseColor("#E2E8F0"))
                setPadding(dp(2), dp(8), dp(2), dp(4))
            }
            val seek = SeekBar(this).apply {
                max = 48
                progress = (customBitrateMbps - 2).coerceIn(0, 48)
                setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                    override fun onProgressChanged(sb: SeekBar?, p: Int, fromUser: Boolean) {
                        customBitrateMbps = p + 2
                        val gbPerHr = customBitrateMbps * 0.45
                        bitrateLabel.text = "自定义目标码率：${customBitrateMbps} Mbps（预估流量约 ${String.format("%.1f", gbPerHr)} GB/小时）"
                    }
                    override fun onStartTrackingTouch(sb: SeekBar?) {}
                    override fun onStopTrackingTouch(sb: SeekBar?) {
                        applyDisplayStreamRequest()
                    }
                })
            }
            qualityCard.addView(bitrateLabel)
            qualityCard.addView(seek)
        }
        drawerContentHost.addView(qualityCard)

        addSectionCaption("多显示屏管理")
        val multiCard = makeDrawerCard()
        addSwitchRow(multiCard, "虚拟超级屏", "在主机端创建并推送独立虚拟扩展屏", virtualSuperDisplay) { enabled ->
            virtualSuperDisplay = enabled
            workspaceType = if (enabled) "extend" else "mirror"
            applyDisplayStreamRequest()
            renderDrawerPage()
        }
        addDivider(multiCard)
        multiCard.addView(TextView(this).apply {
            text = "分辨率选择"
            textSize = 12f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(2), dp(2), 0, dp(4))
        })
        val resList = listOf(
            (1280 to 720) to "720P",
            (1920 to 1080) to "1080P",
            (2560 to 1440) to "2K",
            (3840 to 2160) to "4K"
        )
        addSegmentedRow(multiCard, resList, superDisplayWidth to superDisplayHeight) { (w, h) ->
            superDisplayWidth = w
            superDisplayHeight = h
            applyDisplayStreamRequest()
            renderDrawerPage()
        }
        addDivider(multiCard)
        multiCard.addView(TextView(this).apply {
            text = "画面缩放比例"
            textSize = 12f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(2), dp(2), 0, dp(4))
        })
        addSegmentedRow(
            multiCard,
            listOf(100 to "100%", 150 to "150%", 200 to "200%"),
            displayScalePercent
        ) { scale ->
            displayScalePercent = scale
            applyDisplayTransform()
            renderDrawerPage()
        }
        if (virtualSuperDisplay) {
            addDivider(multiCard)
            multiCard.addView(Button(this).apply {
                text = "退出超级屏（切回主屏镜像）"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.parseColor("#FCA5A5"))
                background = roundedBg("#3A262B", 10)
                setOnClickListener {
                    virtualSuperDisplay = false
                    workspaceType = "mirror"
                    applyDisplayStreamRequest()
                    renderDrawerPage()
                }
            })
        }
        drawerContentHost.addView(multiCard)

        val occCard = makeDrawerCard()
        addSwitchRow(occCard, "自适应防遮挡", "避开顶部状态栏与刘海区域，防止远程菜单被遮挡", antiOcclusionEnabled) {
            antiOcclusionEnabled = it
            applyDisplayTransform()
        }
        drawerContentHost.addView(occCard)
    }

    // --- 二级子页 2：安全 ---
    private fun renderSecuritySubPage() {
        addDrawerSubHeader("安全")
        val card = makeDrawerCard()
        addSwitchRow(card, "远程结束后被控端锁屏", "退出远控时自动向主机下发 Win+L 锁屏", lockHostOnExit) {
            lockHostOnExit = it
        }
        addDivider(card)
        addSwitchRow(card, "被控端静音运行", "远控期间静音被控主机扬声器（仅本机听声）", muteHostWhileControlling) {
            muteHostWhileControlling = it
            Toast.makeText(this, if (it) "已请求被控端静音运行" else "已取消被控端静音", Toast.LENGTH_SHORT).show()
        }
        addDivider(card)
        addSwitchRow(card, "远程结束后恢复被控端声音", "断开会话后自动恢复主机音量", restoreHostAudioOnExit) {
            restoreHostAudioOnExit = it
        }
        addDivider(card)
        addSwitchRow(card, "被控端防窥隐私屏", "隐藏被控端物理显示器画面防止旁人窥屏", privacyScreenEnabled) {
            privacyScreenEnabled = it
            Toast.makeText(this, if (it) "已开启防窥隐私屏策略" else "已关闭防窥隐私屏", Toast.LENGTH_SHORT).show()
        }
        addDivider(card)
        addSwitchRow(card, "同步剪贴板", "允许被控端与本机之间实时同步文本剪贴板", clipboardSyncEnabled) {
            clipboardSyncEnabled = it
        }
        drawerContentHost.addView(card)
    }

    // --- 二级子页 3：外设 ---
    private fun renderPeripheralsSubPage() {
        addDrawerSubHeader("外设")
        addSectionCaption("输入外设状态")
        val statusCard = makeDrawerCard()
        fun addStatusLine(name: String, state: String, ok: Boolean) {
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(2), dp(8), dp(2), dp(8))
            }
            row.addView(TextView(this).apply {
                text = name
                textSize = 13f
                setTextColor(Color.WHITE)
            }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(TextView(this).apply {
                text = state
                textSize = 11.5f
                setTextColor(if (ok) Color.parseColor("#34D399") else Color.parseColor("#94A3B8"))
            })
            statusCard.addView(row)
        }
        addStatusLine("手柄", "虚拟 HID 待接入", false)
        addDivider(statusCard)
        addStatusLine("键盘", if (keyMappingEnabled) "已启用（智能映射）" else "原始透传", true)
        addDivider(statusCard)
        addStatusLine("鼠标", if (inputMode == InputMode.TRACKPAD) "鼠标指针模式" else inputModeLabel(), true)
        drawerContentHost.addView(statusCard)

        addSectionCaption("音频与麦克风")
        val micCard = makeDrawerCard()
        addSwitchRow(micCard, "麦克风共享", "将本机麦克风实时推送至远程主机", micShareEnabled) {
            micShareEnabled = it
            applyAudioState()
            syncUiVisibility()
        }
        addDivider(micCard)
        addSwitchRow(micCard, "在操作顶部快捷栏显示麦克风", "顶部状态栏显示一键静音/开启按钮", showMicInTopBar) {
            showMicInTopBar = it
            syncUiVisibility()
        }
        drawerContentHost.addView(micCard)
    }

    // --- 二级子页 4：更多 ---
    private fun renderMoreSubPage() {
        addDrawerSubHeader("更多")
        addSectionCaption("数位创作与批注")
        val toolsCard = makeDrawerCard()
        addMenuNavRow(toolsCard, "数位笔设置中心", "压感/倾斜") {
            closeDrawer()
            startActivity(Intent(this, PenSettingsActivity::class.java))
        }
        addDivider(toolsCard)
        addMenuNavRow(toolsCard, "独立屏幕批注", "画笔/激光/截图") {
            closeDrawer()
            startActivity(Intent(this, ScreenAnnotationActivity::class.java).apply {
                putExtra("host_alias", hostAlias)
                putExtra("host_address", hostAddress)
                putExtra("host_cert", hostCert)
            })
        }
        drawerContentHost.addView(toolsCard)

        addSectionCaption("指针与压感微调")
        val tuneCard = makeDrawerCard()
        val sensLabel = TextView(this).apply {
            text = "鼠标指针灵敏度：${String.format("%.1fx", mouseSensitivity)}"
            textSize = 12f
            setTextColor(Color.parseColor("#E2E8F0"))
            setPadding(dp(2), dp(4), dp(2), dp(2))
        }
        val sensSeek = SeekBar(this).apply {
            max = 18
            progress = ((mouseSensitivity - 0.6) * 10).toInt().coerceIn(0, 18)
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(sb: SeekBar?, p: Int, fromUser: Boolean) {
                    mouseSensitivity = 0.6 + p * 0.1
                    sensLabel.text = "鼠标指针灵敏度：${String.format("%.1fx", mouseSensitivity)}"
                }
                override fun onStartTrackingTouch(sb: SeekBar?) {}
                override fun onStopTrackingTouch(sb: SeekBar?) {}
            })
        }
        tuneCard.addView(sensLabel)
        tuneCard.addView(sensSeek)
        addDivider(tuneCard)
        addSwitchRow(tuneCard, "手写笔模式允许手指触控", "关闭可防手掌误触", allowFinger) { checked ->
            if (!checked && fingerHeld) resetPointers()
            allowFinger = checked
        }
        drawerContentHost.addView(tuneCard)

        val diagCard = makeDrawerCard()
        diagCard.addView(TextView(this).apply {
            text = "会话诊断：${streamWidth}×${streamHeight} · 已渲染 $rendered 帧 · 丢弃 $dropped 帧 · 解码器 ${decoderMime ?: "待流"}"
            textSize = 11f
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(2), dp(4), dp(2), dp(4))
        })
        drawerContentHost.addView(diagCard)
    }

    // --- 二级子页 5：系统快捷操作 ---
    private fun renderShortcutsSubPage() {
        addDrawerSubHeader("系统快捷操作")
        addSectionCaption("一键下发 HID 组合键至 $hostAlias")
        val card = makeDrawerCard()
        val items = listOf(
            Triple("Ctrl + Alt + Del", "安全选项 / 切换用户", intArrayOf(224, 226, 76)),
            Triple("Win + D", "显示 / 恢复桌面", intArrayOf(227, 7)),
            Triple("Alt + Tab", "切换前台窗口", intArrayOf(226, 43)),
            Triple("Win + L", "锁定远程电脑屏幕", intArrayOf(227, 15)),
            Triple("任务管理器", "Ctrl + Shift + Esc", intArrayOf(224, 225, 41))
        )
        items.forEachIndexed { idx, (title, sub, usages) ->
            if (idx > 0) addDivider(card)
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(4), dp(10), dp(4), dp(10))
                setOnClickListener {
                    sendHidCombo(*usages)
                    Toast.makeText(this@DisplaySessionActivity, "已发送 $title", Toast.LENGTH_SHORT).show()
                }
            }
            val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this).apply {
                text = title
                textSize = 13.5f
                setTextColor(Color.WHITE)
                paint.isFakeBoldText = true
            })
            col.addView(TextView(this).apply {
                text = sub
                textSize = 11f
                setTextColor(Color.parseColor("#94A3B8"))
            })
            row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(TextView(this).apply {
                text = "发送"
                textSize = 11.5f
                setTextColor(Color.WHITE)
                background = roundedBg("#2563EB", 8)
                setPadding(dp(10), dp(5), dp(10), dp(5))
            })
            card.addView(row)
        }
        drawerContentHost.addView(card)
    }

    private fun sendHidCombo(vararg usages: Int) {
        val mapping = if (keyMappingEnabled) "smart" else "raw"
        for (u in usages) {
            send(JSONObject().put("type", "INPUT_KEY").put("usage", u).put("down", true).put("modifiers", 0).put("mapping", mapping))
        }
        for (u in usages.reversedArray()) {
            send(JSONObject().put("type", "INPUT_KEY").put("usage", u).put("down", false).put("modifiers", 0).put("mapping", mapping))
        }
    }

    private fun toggleScreenOrientation() {
        requestedOrientation = if (resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE) {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        } else {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        }
    }

    private fun applyAudioState() {
        if (client != 0L) {
            runCatching { NativeBridge.setAudio(client, micShareEnabled, audioReceive) }
        }
    }

    private fun targetMbps() = if (qualityMode == "custom") customBitrateMbps else when (qualityPreset) {
        "hd" -> 8
        "uhd" -> 14
        "lossless" -> 30
        else -> 0
    }
    private fun applyDisplayStreamRequest() {
        if (client == 0L || tabletOnlyBlackMode) return
        val mode = if (virtualSuperDisplay) "extend" else "mirror"
        val w = superDisplayWidth.coerceIn(640, 3840)
        val h = superDisplayHeight.coerceIn(480, 2160)
        runCatching {
            check(NativeBridge.requestHostStream(client, mode, w, h, targetFps, targetMbps()))
        }.onSuccess { statusLabel.text = "$hostAlias · 等待主机确认画面" }
         .onFailure { statusLabel.text = "推流请求失败，请重试" }
    }

    private fun exitRemoteSession() {
        if (lockHostOnExit && connected) {
            sendHidCombo(227, 15) // Win+L
        }
        reclaim()
        finish()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        streamWidth = resources.displayMetrics.widthPixels.coerceIn(640, 3840)
        streamHeight = resources.displayMetrics.heightPixels.coerceIn(480, 2160)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        connectIfReady()
    }

    private fun connectIfReady() {
        if (!inputForeground || isFinishing || isDestroyed) return
        if (!tabletOnlyBlackMode && !surface.holder.surface.isValid) return
        if (hostAddress.isEmpty() || hostCert.isEmpty()) return
        if (client != 0L) return
        val w = resources.displayMetrics.widthPixels.coerceIn(640, 3840)
        val h = resources.displayMetrics.heightPixels.coerceIn(480, 2160)
        val cfg = JSONObject()
            .put("identity_dir", HostStore.identityDir(this).absolutePath)
            .put("peer_certificate", hostCert)
            .put("address", hostAddress)
            .put("alternatives", HostStore.alternatives(this, hostCert))
            .put("codecs", JSONArray().put("hevc").put("h264"))
            .put("width", w)
            .put("height", h)
            .put("auto_exit_secs", 0)
        runCatching {
            client = DisplayPeer.attach(this, hostCert, cfg.toString(), this)
            NativeBridge.setAudio(client, micShareEnabled, audioReceive)
            networkCallback = NetworkDiscoveryHelper.registerNetworkCallback(this) {
                if (client != 0L) NativeBridge.reconnectNow(client)
            }
        }.onFailure { err ->
            statusLabel.text = "连接启动失败: ${err.message}"
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}

    // Caller holds codecLock. Detach first so a vendor codec failure cannot poison the next stream.
    private fun resetDecoder() {
        val previous = decoder
        decoder = null
        decoderMime = null
        if (previous != null) {
            runCatching { previous.stop() }
            runCatching { previous.release() }
        }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        synchronized(codecLock) {
            resetDecoder()
        }
    }

    private fun buildWaitingOverlay(): LinearLayout {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(Color.parseColor("#E60F172A"))
            setPadding(dp(24), dp(24), dp(24), dp(24))
        }
        box.addView(TextView(this).apply {
            text = hostAlias
            textSize = 20f
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
        })
        waitingStatus = TextView(this).apply {
            text = "正在连接 $hostAlias ($hostAddress)…"
            textSize = 13f
            setTextColor(Color.parseColor("#93C5FD"))
            gravity = Gravity.CENTER
            setPadding(0, dp(8), 0, dp(16))
        }
        box.addView(waitingStatus)
        if (!tabletOnlyBlackMode) {
            val retryBtn = Button(this).apply {
                text = if (workspaceType == "extend") "重新请求扩展屏" else "重新请求画面"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.WHITE)
                background = roundedBg("#2563EB", 10)
                setPadding(dp(18), dp(8), dp(18), dp(8))
                setOnClickListener {
                    requestStreamFromHost(if (virtualSuperDisplay) "extend" else "mirror")
                }
            }
            box.addView(retryBtn)
        } else {
            box.visibility = View.GONE
        }
        return box
    }

    private fun buildStylusToolbar(): LinearLayout {
        val col = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg("#D91D2028", 14, "#363B48", 1)
            setPadding(dp(8), dp(10), dp(8), dp(10))
        }
        col.addView(TextView(this).apply {
            text = "收起 ✕"
            textSize = 11f
            gravity = Gravity.CENTER
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(dp(4), dp(2), dp(4), dp(8))
            setOnClickListener { stylusToolbar.visibility = View.GONE }
        })
        fun sendShortcut(usage: Int, ctrl: Boolean = false) {
            if (ctrl) sendHidCombo(224, usage) else sendHidCombo(usage)
        }
        fun addTool(label: String, action: () -> Unit) {
            col.addView(Button(this).apply {
                text = label
                isAllCaps = false
                textSize = 11f
                maxLines = 1
                setTextColor(Color.WHITE)
                background = roundedBg("#2B2F3A", 8)
                setPadding(dp(8), dp(4), dp(8), dp(4))
                layoutParams = LinearLayout.LayoutParams(dp(74), dp(34)).apply { bottomMargin = dp(6) }
                setOnClickListener { action() }
            })
        }
        addTool("撤销") { sendShortcut(29, ctrl = true) } // Ctrl+Z
        addTool("重做") { sendShortcut(28, ctrl = true) } // Ctrl+Y
        addTool("画笔") { sendShortcut(5) }               // B
        addTool("橡皮") { sendShortcut(8) }               // E
        addTool("放大") { sendShortcut(46, ctrl = true) } // Ctrl+=
        addTool("缩小") { sendShortcut(45, ctrl = true) } // Ctrl+-
        val curveBtn = Button(this).apply {
            text = "线性压感"
            isAllCaps = false
            textSize = 10f
            setTextColor(Color.WHITE)
            background = roundedBg("#2563EB", 8)
            layoutParams = LinearLayout.LayoutParams(dp(74), dp(34))
            setOnClickListener {
                when {
                    pressureGamma == 1.0 -> {
                        pressureGamma = 0.65
                        text = "轻压敏感"
                    }
                    pressureGamma < 1.0 -> {
                        pressureGamma = 1.45
                        text = "硬笔防抖"
                    }
                    else -> {
                        pressureGamma = 1.0
                        text = "线性压感"
                    }
                }
            }
        }
        col.addView(curveBtn)
        return col
    }

    private fun requestStreamFromHost(mode: String) {
        if (client == 0L) return
        val w = superDisplayWidth
        val h = superDisplayHeight
        waitingStatus.text = if (mode == "extend") "正在请求 $hostAlias 创建并推送无线扩展屏…" else "正在请求 $hostAlias 镜像主屏画面…"
        runCatching {
            check(NativeBridge.requestHostStream(client, mode, w, h, targetFps, targetMbps())) { "请求队列已满" }
        }.onFailure { err ->
            waitingStatus.text = "推流请求发送失败：${err.message}"
        }
    }

    private var inputForeground = false
    override fun onPause() {
        inputForeground = false
        output.silence()
        micShareEnabled = false
        if (client != 0L) runCatching { NativeBridge.setAudio(client, false, false) }
        resetPointers()
        if (client != 0L) runCatching { NativeBridge.requestInputFocus(client, false) }
        super.onPause()
    }
    override fun onResume() {
        super.onResume()
        inputForeground = true
        connectIfReady()
        if (client != 0L) runCatching { NativeBridge.setAudio(client, false, audioReceive) }
        if (client != 0L) runCatching { NativeBridge.requestInputFocus(client, true) }
    }

    override fun onStop() {
        // A hidden tablet must not renew input or keep mirror takeover alive.
        // Preserve virtual outputs and the short rotation handoff.
        if (!virtualSuperDisplay && !isChangingConfigurations) reclaim()
        super.onStop()
    }

    private fun send(frame: JSONObject) {
        if (client == 0L) return
        runCatching {
            val ok = NativeBridge.sendInput(client, frame.toString())
            if (!ok && connected && inputForeground && frame.optString("type")!="INPUT_RELEASE_ALL") {
                NativeBridge.requestInputFocus(client, true)
            }
        }
    }

    private fun reclaim() {
        connected = false
        videoAllowed = false
        NetworkDiscoveryHelper.unregisterNetworkCallback(this, networkCallback)
        networkCallback = null
        if (client != 0L) {
            runCatching { resetPointers() }
            DisplayPeer.detach(this, isChangingConfigurations)
            client = 0L
        }
        synchronized(codecLock) {
            resetDecoder()
        }
        output.silence()
    }

    override fun onDestroy() {
        reclaim()
        super.onDestroy()
    }

    override fun onData(mime: String, bytes: ByteArray) {
        if (mime == "audio/pcm-s16le-48000-stereo" && audioReceive) {
            if (inputForeground) output.play(bytes)
            return
        }
        val session = client
        if (clipboardSyncEnabled && session != 0L) {
            ClipboardImageProvider.deliver(this, mime, bytes) {
                clipboardSyncEnabled && session == client && !isDestroyed
            }
        }
    }

    override fun onState(json: String) {
        val state = runCatching { JSONObject(json) }.getOrNull() ?: return
        if (state.optString("event") == "audio.epoch" || state.optString("state") in listOf("disconnected","stopped")) output.silence()
        val source = client
        Handler(Looper.getMainLooper()).post {
            if (source == 0L || source != client || isDestroyed || isFinishing) return@post
            when (state.optString("state")) {
                "connecting" -> {
                    connected = false
                    statusLabel.text = "正在连接 $hostAlias (${state.optString("address")})…"
                    waitingStatus.text = "正在与 $hostAlias 建立 mTLS QUIC 加密连接…"
                }
                "connected" -> {
                    if (connected || isDestroyed || isFinishing) return@post
                    connected = true
                    if (client != 0L) runCatching { NativeBridge.setAudio(client, micShareEnabled && inputForeground, audioReceive && inputForeground) }
                    if (state.optBoolean("resumed")) return@post
                    if (tabletOnlyBlackMode) {
                        waitingOverlay.visibility = View.GONE
                        statusLabel.text = "$hostAlias · 数位板"
                    } else {
                        statusLabel.text = "$hostAlias · 等待首帧"
                        requestStreamFromHost(if (virtualSuperDisplay) "extend" else "mirror")
                    }
                }
                "disconnected" -> {
                    connected = false
                    val err = state.optString("error")
                    statusLabel.text = if (err.isNotBlank()) "断开重连中 · $err" else "连接中断，正在自动重连 $hostAlias…"
                    waitingStatus.text = statusLabel.text
                    waitingOverlay.visibility = View.VISIBLE
                }
                "stopped" -> {
                    connected = false
                    statusLabel.text = "连接已停止"
                    reclaim()
                    if (inputForeground) surface.postDelayed({ connectIfReady() }, 500)
                }
            }
            if (state.optString("type") == "module_reply" && !state.isNull("error")) {
                val err = state.optString("error")
                if (err.isNotBlank()) {
                    val reason = when {
                        err.contains("no unoccupied") -> "没有空闲的虚拟显示输出。请在电脑上检查虚拟显示器，或返回选择镜像屏。"
                        err.contains("MttVDD") -> "电脑缺少可用的虚拟显示驱动。可返回选择镜像屏。"
                        else -> err
                    }
                    statusLabel.text = "$hostAlias · 显示未启动"
                    waitingStatus.text = reason
                }
            }
        }
        if (state.optString("state") in listOf("disconnected", "stopped")) {
            videoAllowed = false
            synchronized(codecLock) { resetDecoder() }
        }
        when (state.optString("event")) {
            "video.spec" -> {
                videoSession = state.optLong("session", 0)
                synchronized(codecLock) {
                    resetDecoder()
                    state.optJSONObject("spec")?.let { spec ->
                        streamWidth = spec.optInt("width", 1920)
                        streamHeight = spec.optInt("height", 1080)
                    }
                }
                videoAllowed = true
                Handler(Looper.getMainLooper()).post {
                    val rate = state.optJSONObject("spec")?.optInt("refresh_hz") ?: 0
                    statusLabel.text = "$hostAlias · ${streamWidth}×${streamHeight} · 上限 $rate fps"
                }
            }
            "video.stopped" -> {
                if (state.optLong("session", 0) == 0L || state.optLong("session", 0) == videoSession) {
                    videoAllowed = false
                    Handler(Looper.getMainLooper()).post {
                        if (videoAllowed || isDestroyed || isFinishing) return@post
                        synchronized(codecLock) {
                            resetDecoder()
                        }
                        runCatching {
                            val c = surface.holder.lockCanvas()
                            if (c != null) {
                                c.drawColor(Color.BLACK)
                                surface.holder.unlockCanvasAndPost(c)
                            }
                        }
                    }
                }
            }
        }
    }

    private fun createDecoderWithFallback(mime: String, w: Int, h: Int): MediaCodec {
        val fmt = MediaFormat.createVideoFormat(mime, w, h)
        if (Build.VERSION.SDK_INT >= 30) {
            fmt.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        }
        val infos = MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos
            .filter { !it.isEncoder && it.supportedTypes.contains(mime) }
        val ordered = if (Build.VERSION.SDK_INT >= 29) {
            infos.sortedByDescending { it.isHardwareAccelerated }
        } else {
            infos
        }
        fun start(codec: MediaCodec): MediaCodec {
            try {
                codec.configure(fmt, surface.holder.surface, null, 0)
                codec.start()
                return codec
            } catch (error: Exception) {
                runCatching { codec.release() }
                throw error
            }
        }
        for (info in ordered) {
            try {
                val codec = start(MediaCodec.createByCodecName(info.name))
                Log.i("TunaKVM", "decoder started: ${info.name}")
                return codec
            } catch (e: Exception) {
                Log.w("TunaKVM", "decoder ${info.name} failed, trying fallback", e)
            }
        }
        return start(MediaCodec.createDecoderByType(mime))
    }

    override fun onVideoFrame(
        buffer: ByteBuffer,
        token: Long,
        mime: String,
        ptsUs: Long,
        flags: Int,
        session: Long
    ) {
        try {
            synchronized(codecLock) {
                if (!videoAllowed || (session != 0L && session != videoSession) || !surface.holder.surface.isValid) return
                if (decoderMime != mime || decoder == null) {
                    resetDecoder()
                    decoder = createDecoderWithFallback(mime, streamWidth, streamHeight)
                    decoderMime = mime
                }
                val codec = decoder ?: return
                drain(codec, 0)
                var index = codec.dequeueInputBuffer(10_000)
                if (index < 0) {
                    drain(codec, 10_000)
                    index = codec.dequeueInputBuffer(10_000)
                }
                if (index < 0) {
                    dropped++
                    return
                }
                val input = checkNotNull(codec.getInputBuffer(index))
                val size = buffer.remaining()
                check(input.remaining() >= size) { "Encoded frame exceeds input capacity" }
                input.put(buffer)
                codec.queueInputBuffer(index, 0, size, ptsUs, flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG)
                drain(codec, 10_000)
            }
        } catch (e: Exception) {
            Log.e("TunaKVM", "decoder frame error", e)
            synchronized(codecLock) {
                resetDecoder()
            }
        } finally {
            NativeBridge.releaseFrame(token)
        }
    }

    private fun drain(codec: MediaCodec, waitUs: Long) {
        val info = MediaCodec.BufferInfo()
        var wait = waitUs
        repeat(16) {
            val output = codec.dequeueOutputBuffer(info, wait)
            wait = 0
            if (output >= 0) {
                codec.releaseOutputBuffer(output, videoAllowed)
                if (videoAllowed) {
                    rendered++
                    if (rendered == 1L) {
                        Handler(Looper.getMainLooper()).post {
                            waitingOverlay.visibility = View.GONE
                        }
                    }
                }
            } else if (output != MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                return
            }
        }
    }

    private fun resetPointers() {
        penId = -1
        fingerHeld = false
        activeMouseButtonsMask = 0
        send(JSONObject().put("type", "INPUT_RELEASE_ALL"))
    }

    inner class DisplayInputSurface : SurfaceView(this@DisplaySessionActivity) {
        private var lastX = 0f
        private var lastY = 0f

        init {
            isFocusable = true
            isFocusableInTouchMode = true
        }

        override fun onCheckIsTextEditor() = true

        override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
            outAttrs.inputType = android.text.InputType.TYPE_CLASS_TEXT
            return object : BaseInputConnection(this, false) {
                override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                    if (viewOnlyMode) return true
                    send(JSONObject().put("type", "INPUT_TEXT").put("commit_text", text?.toString() ?: "").put("composing_text", ""))
                    return true
                }
                override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
                    if (viewOnlyMode) return true
                    send(JSONObject().put("type", "INPUT_TEXT").put("commit_text", "").put("composing_text", text?.toString() ?: ""))
                    return true
                }
            }
        }

        override fun onGenericMotionEvent(event: MotionEvent): Boolean {
            return if (event.isFromSource(InputDevice.SOURCE_STYLUS)) onTouchEvent(event) else super.onGenericMotionEvent(event)
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            if (viewOnlyMode) return true
            val action = event.actionMasked
            if (action == MotionEvent.ACTION_CANCEL) {
                resetPointers()
                return true
            }
            fun penAt(i: Int) = event.getToolType(i) == MotionEvent.TOOL_TYPE_STYLUS ||
                event.getToolType(i) == MotionEvent.TOOL_TYPE_ERASER
            val idx = if (action == MotionEvent.ACTION_MOVE) {
                if (penId >= 0) event.findPointerIndex(penId)
                else (0 until event.pointerCount).firstOrNull { penAt(it) } ?: 0
            } else event.actionIndex
            if (idx < 0) {
                resetPointers()
                return true
            }
            if (penId >= 0 && event.getPointerId(idx) != penId) return true
            val isPen = penAt(idx)
            if (!isPen && (penId >= 0 || (inputMode == InputMode.STYLUS && !allowFinger))) return true
            if (isPen) {
                if (fingerHeld) resetPointers()
                penId = when (action) {
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_HOVER_EXIT -> -1
                    else -> event.getPointerId(idx)
                }
                val hover = event.actionMasked == MotionEvent.ACTION_HOVER_MOVE || event.actionMasked == MotionEvent.ACTION_HOVER_ENTER
                val contact = event.actionMasked in intArrayOf(MotionEvent.ACTION_MOVE, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN)
                val tilt = event.getAxisValue(MotionEvent.AXIS_TILT, idx).toDouble()
                val orient = event.getAxisValue(MotionEvent.AXIS_ORIENTATION, idx).toDouble()
                val penProf = PenConfigStore.load(context)
                val rawPressure = if (contact) event.getPressure(idx).coerceIn(0f, 1f) else 0f
                val curvedPressure = if (rawPressure > 0f) {
                    penProf.mapPressure(rawPressure)
                } else 0f
                val distance = if (penProf.hoverEnabled) event.getAxisValue(MotionEvent.AXIS_DISTANCE, idx).coerceAtLeast(0f) else 0f
                val rotationDeg = if (penProf.rotationEnabled) Math.toDegrees(orient) else 0.0
                val tiltX = if (penProf.tiltEnabled) Math.toDegrees(kotlin.math.atan(kotlin.math.tan(tilt) * kotlin.math.sin(orient))) else 0.0
                val tiltY = if (penProf.tiltEnabled) Math.toDegrees(kotlin.math.atan(kotlin.math.tan(tilt) * kotlin.math.cos(orient))) else 0.0
                send(
                    JSONObject()
                        .put("type", "INPUT_PEN")
                        .put("x", (event.getX(idx) / width.coerceAtLeast(1)).coerceIn(0f, 1f))
                        .put("y", (event.getY(idx) / height.coerceAtLeast(1)).coerceIn(0f, 1f))
                        .put("pressure", curvedPressure)
                        .put("tilt_x", tiltX)
                        .put("tilt_y", tiltY)
                        .put("hover", hover && penProf.hoverEnabled)
                        .put("tip_down", contact && penProf.tipAction != "disabled")
                        .put("distance", distance)
                        .put("rotation", rotationDeg)
                        .put("timestamp_us", event.eventTime * 1000L)
                        .put("buttons", event.buttonState and 127)
                        .put("eraser", event.getToolType(idx) == MotionEvent.TOOL_TYPE_ERASER)
                        .put("palm_rejection", true)
                )
                return true
            }
            if (inputMode == InputMode.TRACKPAD) {
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        lastX = event.x
                        lastY = event.y
                    }
                    MotionEvent.ACTION_MOVE -> {
                        val dx = (event.x - lastX).toDouble() * mouseSensitivity
                        val dy = (event.y - lastY).toDouble() * mouseSensitivity
                        lastX = event.x
                        lastY = event.y
                        if (event.pointerCount >= 2) {
                            sendPointerDelta(0.0, 0.0, activeMouseButtonsMask, dy * 2.0)
                        } else {
                            sendPointerDelta(dx, dy, activeMouseButtonsMask, 0.0)
                        }
                    }
                }
                return true
            }
            // Single finger emulates a desktop pointer. Never synthesize pen pressure.
            val held = event.pointerCount == 1 && (action == MotionEvent.ACTION_DOWN ||
                (fingerHeld && action == MotionEvent.ACTION_MOVE))
            if (!held && !fingerHeld) return true
            fingerHeld = held
            send(JSONObject().put("type", "INPUT_POINTER").put("dx", 0).put("dy", 0)
                .put("absolute", JSONArray().put((event.x / width.coerceAtLeast(1)).coerceIn(0f, 1f))
                    .put((event.y / height.coerceAtLeast(1)).coerceIn(0f, 1f)))
                .put("buttons", if (held) 1 else 0).put("wheel", JSONArray().put(0).put(0)))
            return true
        }
    }
}
