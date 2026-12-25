package org.tunakvm.bridge

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.hardware.camera2.*
import android.hardware.camera2.params.MeteringRectangle
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Range
import android.util.Size
import android.view.*
import android.widget.*
import kotlin.math.roundToInt

/**
 * 原生相机级摄像头共享页面：
 * - TextureView 全屏高质感预览（正确纵横比、镜像翻转、0°/90°/180°/270° 旋转）
 * - 前/后置切换、硬件分辨率（720p/1080p/4K）、帧率（30/60 FPS）、变焦滑块 + 1x/2x/3x 快捷倍率
 * - 曝光补偿（EV）滑块、点击画面自动对焦（Tap-to-Focus + 黄色聚焦动画框）、补光灯（Torch）开关
 */
class CameraBridgeActivity : Activity(), TextureView.SurfaceTextureListener {
    private lateinit var textureView: TextureView
    private lateinit var focusOverlay: FocusBoxOverlay
    private lateinit var topStatusText: TextView
    private lateinit var zoomLabel: TextView
    private lateinit var zoomSeek: SeekBar
    private lateinit var evLabel: TextView
    private lateinit var evSeek: SeekBar
    private lateinit var resBtn: Button
    private lateinit var fpsBtn: Button
    private lateinit var torchBtn: Button
    private lateinit var mirrorBtn: Button
    private lateinit var rotateBtn: Button
    private lateinit var lensBtn: Button
    private lateinit var zoomQuickRow: LinearLayout

    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var previewRequestBuilder: CaptureRequest.Builder? = null
    private var currentCharacteristics: CameraCharacteristics? = null
    private var bgThread: HandlerThread? = null
    private var bgHandler: Handler? = null
    private val mainHandler = Handler(Looper.getMainLooper())

    private var hostAlias = "目标电脑"
    private var useFront = true
    private var mirrorPreview = true
    private var userRotationDeg = 0 // 0, 90, 180, 270
    private var targetFps = 30
    private var torchEnabled = false
    private var hasFlash = false

    private var supportedResOptions: List<Pair<String, Size>> = listOf("1080P" to Size(1920, 1080))
    private var selectedResIndex = 0
    private var activePreviewSize = Size(1920, 1080)

    private var minZoom = 1.0f
    private var maxZoom = 1.0f
    private var currentZoom = 1.0f

    private var evMin = 0
    private var evMax = 0
    private var evStep = 0.33f
    private var currentEv = 0

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun pillBg(fillHex: String, radiusDp: Int = 12, strokeHex: String? = null): GradientDrawable {
        return GradientDrawable().apply {
            setColor(Color.parseColor(fillHex))
            cornerRadius = dp(radiusDp).toFloat()
            if (strokeHex != null) setStroke(dp(1), Color.parseColor(strokeHex))
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "目标电脑" }

        val root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }

        // 全屏预览 TextureView
        textureView = TextureView(this).apply {
            surfaceTextureListener = this@CameraBridgeActivity
        }
        root.addView(textureView, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))

        // 黄色聚焦动画框覆盖层 + 点击对焦手势
        focusOverlay = FocusBoxOverlay()
        focusOverlay.setOnTouchListener { _, event ->
            if (event.actionMasked == MotionEvent.ACTION_UP) {
                triggerTapToFocus(event.x, event.y)
            }
            true
        }
        root.addView(focusOverlay, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))

        // 顶部半透明专业信息条
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#B814171F"))
            }
            setPadding(dp(14), dp(10), dp(14), dp(10))
        }
        val backBtn = makeChipBtn("‹ 返回", "#2B2F3A") { finish() }
        topStatusText = TextView(this).apply {
            text = "摄像头共享 · 目标：$hostAlias"
            setTextColor(Color.WHITE)
            textSize = 13f
            setPadding(dp(12), 0, dp(10), 0)
            maxLines = 2
        }
        resBtn = makeChipBtn("1080P", "#2B2F3A") { cycleResolution() }
        fpsBtn = makeChipBtn("30 FPS", "#2B2F3A") { toggleFps() }
        topBar.addView(backBtn)
        topBar.addView(topStatusText, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        shareButton = makeChipBtn("开始发送", "#175BC5") {
            if (owner != null) stopSending()
            else {
                val host = HostStore.list(this).find { it.fingerprint == intent.getStringExtra("camera_peer") }
                val token = Any()
                if (host == null || captureSession == null ||
                    !MediaBridgeManager.startCamera(applicationContext, host, token)) {
                    Toast.makeText(this, "请检查相机、配对和当前上线目标", Toast.LENGTH_SHORT).show()
                } else {
                    owner = token
                    shareButton.text = "停止发送"
                }
            }
        }
        topBar.addView(shareButton)
        topBar.addView(resBtn, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(34)).apply { marginEnd = dp(6) })
        topBar.addView(fpsBtn, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(34)))
        root.addView(topBar, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.TOP
        ))

        // 底部半透明专业相机控制面板
        val bottomPanel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#CC161922"))
                cornerRadii = floatArrayOf(dp(18).toFloat(), dp(18).toFloat(), dp(18).toFloat(), dp(18).toFloat(), 0f, 0f, 0f, 0f)
                setStroke(dp(1), Color.parseColor("#2A3040"))
            }
            setPadding(dp(16), dp(12), dp(16), dp(16))
        }

        // 快捷变焦倍率按钮行（1x / 2x / 3x）+ 变焦滑块
        val zoomRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(6))
        }
        zoomLabel = TextView(this).apply {
            text = "变焦 1.0x"
            textSize = 11.5f
            setTextColor(Color.parseColor("#E2E8F0"))
            layoutParams = LinearLayout.LayoutParams(dp(72), LinearLayout.LayoutParams.WRAP_CONTENT)
        }
        zoomSeek = SeekBar(this).apply {
            max = 100
            progress = 0
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(sb: SeekBar?, p: Int, fromUser: Boolean) {
                    if (!fromUser) return
                    val ratio = minZoom + (maxZoom - minZoom) * (p / 100f)
                    applyZoom(ratio, updateSeek = false)
                }
                override fun onStartTrackingTouch(sb: SeekBar?) {}
                override fun onStopTrackingTouch(sb: SeekBar?) {}
            })
        }
        zoomQuickRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        zoomRow.addView(zoomLabel)
        zoomRow.addView(zoomSeek, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        zoomRow.addView(zoomQuickRow)
        bottomPanel.addView(zoomRow)

        // 曝光补偿（EV）滑块行
        val evRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(10))
        }
        evLabel = TextView(this).apply {
            text = "曝光 +0.0"
            textSize = 11.5f
            setTextColor(Color.parseColor("#E2E8F0"))
            layoutParams = LinearLayout.LayoutParams(dp(72), LinearLayout.LayoutParams.WRAP_CONTENT)
        }
        evSeek = SeekBar(this).apply {
            max = 10
            progress = 5
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(sb: SeekBar?, p: Int, fromUser: Boolean) {
                    if (!fromUser || evMax <= evMin) return
                    currentEv = evMin + p
                    applyExposureCompensation(currentEv)
                }
                override fun onStartTrackingTouch(sb: SeekBar?) {}
                override fun onStopTrackingTouch(sb: SeekBar?) {}
            })
        }
        evRow.addView(evLabel)
        evRow.addView(evSeek, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        bottomPanel.addView(evRow)

        // 底部主控按钮栏：前/后置切换、补光灯、镜像、旋转
        val actionsRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        lensBtn = makeActionTile("前置镜头", "#2563EB") {
            useFront = !useFront
            mirrorPreview = useFront
            torchEnabled = false
            reopenCamera()
        }
        torchBtn = makeActionTile("补光灯 关", "#2B2F3A") {
            toggleTorch()
        }
        mirrorBtn = makeActionTile("镜像 开", "#2563EB") {
            mirrorPreview = !mirrorPreview
            updateMirrorAndRotateButtons()
            configureTransform(textureView.width, textureView.height)
        }
        rotateBtn = makeActionTile("旋转 0°", "#2B2F3A") {
            userRotationDeg = (userRotationDeg + 90) % 360
            updateMirrorAndRotateButtons()
            configureTransform(textureView.width, textureView.height)
        }
        listOf(lensBtn, torchBtn, mirrorBtn, rotateBtn).forEachIndexed { idx, btn ->
            actionsRow.addView(btn, LinearLayout.LayoutParams(0, dp(40), 1f).apply {
                if (idx > 0) marginStart = dp(8)
            })
        }
        bottomPanel.addView(actionsRow)

        root.addView(bottomPanel, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.BOTTOM
        ))

        setContentView(root)
        updateMirrorAndRotateButtons()

        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.CAMERA), 88)
        }
    }

    private fun makeChipBtn(label: String, bgHex: String, onClick: () -> Unit): Button = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 11.5f
        setTextColor(Color.WHITE)
        background = pillBg(bgHex, 10, "#33FFFFFF")
        setPadding(dp(10), dp(4), dp(10), dp(4))
        minWidth = 0
        minimumWidth = 0
        minHeight = dp(34)
        minimumHeight = dp(34)
        setOnClickListener { onClick() }
    }

    private fun makeActionTile(label: String, bgHex: String, onClick: () -> Unit): Button = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 12f
        setTextColor(Color.WHITE)
        background = pillBg(bgHex, 12, "#33FFFFFF")
        setPadding(dp(6), dp(6), dp(6), dp(6))
        minWidth = 0
        minimumWidth = 0
        setOnClickListener { onClick() }
    }

    private fun updateMirrorAndRotateButtons() {
        lensBtn.text = if (useFront) "前置镜头" else "后置镜头"
        mirrorBtn.text = if (mirrorPreview) "镜像 开" else "镜像 关"
        mirrorBtn.background = pillBg(if (mirrorPreview) "#2563EB" else "#2B2F3A", 12, "#33FFFFFF")
        rotateBtn.text = "旋转 ${userRotationDeg}°"
        rotateBtn.background = pillBg(if (userRotationDeg != 0) "#2563EB" else "#2B2F3A", 12, "#33FFFFFF")
        torchBtn.text = if (!hasFlash || useFront) "补光灯 不可用" else if (torchEnabled) "补光灯 开" else "补光灯 关"
        torchBtn.background = pillBg(if (torchEnabled) "#2563EB" else "#2B2F3A", 12, "#33FFFFFF")
        torchBtn.alpha = if (!hasFlash || useFront) 0.45f else 1.0f
    }

    private fun rebuildZoomQuickButtons() {
        zoomQuickRow.removeAllViews()
        val presets = listOf(1.0f, 2.0f, 3.0f).filter { it <= maxZoom + 0.05f }
        presets.forEach { z ->
            val active = kotlin.math.abs(currentZoom - z) < 0.15f
            val btn = TextView(this).apply {
                text = "${z.toInt()}x"
                textSize = 11f
                gravity = Gravity.CENTER
                setTextColor(Color.WHITE)
                background = pillBg(if (active) "#2563EB" else "#2B2F3A", 14)
                setPadding(dp(8), dp(4), dp(8), dp(4))
                setOnClickListener { applyZoom(z.coerceIn(minZoom, maxZoom), updateSeek = true) }
            }
            zoomQuickRow.addView(btn, LinearLayout.LayoutParams(dp(34), dp(28)).apply { marginStart = dp(4) })
        }
    }

    private fun cycleResolution() {
        if (supportedResOptions.size <= 1) return
        selectedResIndex = (selectedResIndex + 1) % supportedResOptions.size
        reopenCamera()
    }

    private fun toggleFps() {
        targetFps = if (targetFps == 30) 60 else 30
        fpsBtn.text = "$targetFps FPS"
        fpsBtn.background = pillBg(if (targetFps == 60) "#2563EB" else "#2B2F3A", 10, "#33FFFFFF")
        applyRepeatingParameters()
    }

    private fun toggleTorch() {
        if (!hasFlash || useFront) {
            Toast.makeText(this, "当前镜头不支持补光灯", Toast.LENGTH_SHORT).show()
            return
        }
        torchEnabled = !torchEnabled
        updateMirrorAndRotateButtons()
        applyRepeatingParameters()
    }

    private fun applyZoom(zoom: Float, updateSeek: Boolean) {
        currentZoom = zoom.coerceIn(minZoom, maxZoom)
        zoomLabel.text = "变焦 ${String.format("%.1fx", currentZoom)}"
        if (updateSeek && maxZoom > minZoom) {
            zoomSeek.progress = (((currentZoom - minZoom) / (maxZoom - minZoom)) * 100f).roundToInt().coerceIn(0, 100)
        }
        rebuildZoomQuickButtons()
        applyRepeatingParameters()
    }

    private fun applyExposureCompensation(ev: Int) {
        currentEv = ev.coerceIn(evMin, evMax)
        val evVal = currentEv * evStep
        evLabel.text = String.format("曝光 %+.1f", evVal)
        applyRepeatingParameters()
    }

    private fun applyRepeatingParameters() {
        try { configureRepeating() } catch (_: Exception) { closeCamera() }
    }
    private fun configureRepeating() {
        val session = captureSession ?: return
        val builder = previewRequestBuilder ?: return
        val chars = currentCharacteristics ?: return

        // 帧率范围
        val ranges = chars.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES)
        if (ranges != null && ranges.isNotEmpty()) {
            val best = ranges.firstOrNull { it.upper == targetFps && it.lower == targetFps }
                ?: ranges.firstOrNull { it.upper == targetFps }
                ?: ranges.minByOrNull { kotlin.math.abs(it.upper - targetFps) }
            if (best != null) {
                builder.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, best)
            }
        }

        // 变焦（API 30+ 优先 CONTROL_ZOOM_RATIO，否则 SCALER_CROP_REGION）
        if (Build.VERSION.SDK_INT >= 30 && maxZoom > 1.0f) {
            builder.set(CaptureRequest.CONTROL_ZOOM_RATIO, currentZoom.coerceIn(minZoom, maxZoom))
        } else {
            val activeArray = chars.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)
            if (activeArray != null && maxZoom > 1.0f) {
                val cropW = (activeArray.width() / currentZoom).toInt().coerceAtLeast(1)
                val cropH = (activeArray.height() / currentZoom).toInt().coerceAtLeast(1)
                val dx = (activeArray.width() - cropW) / 2
                val dy = (activeArray.height() - cropH) / 2
                builder.set(CaptureRequest.SCALER_CROP_REGION, Rect(dx, dy, dx + cropW, dy + cropH))
            }
        }

        // 曝光补偿
        if (evMax > evMin) {
            builder.set(CaptureRequest.CONTROL_AE_EXPOSURE_COMPENSATION, currentEv.coerceIn(evMin, evMax))
        }

        // 补光灯
        builder.set(
            CaptureRequest.FLASH_MODE,
            if (torchEnabled && hasFlash && !useFront) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF
        )

        session.setRepeatingRequest(builder.build(), null, bgHandler)
    }

    private fun triggerTapToFocus(viewX: Float, viewY: Float) {
        focusOverlay.showAt(viewX, viewY)
        val session = captureSession ?: return
        val builder = previewRequestBuilder ?: return
        val chars = currentCharacteristics ?: return
        val activeArray = chars.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE) ?: return
        val maxAfRegions = chars.get(CameraCharacteristics.CONTROL_MAX_REGIONS_AF) ?: 0
        val maxAeRegions = chars.get(CameraCharacteristics.CONTROL_MAX_REGIONS_AE) ?: 0

        val nx = (viewX / textureView.width.coerceAtLeast(1)).coerceIn(0f, 1f)
        val ny = (viewY / textureView.height.coerceAtLeast(1)).coerceIn(0f, 1f)
        val cx = (nx * activeArray.width()).toInt().coerceIn(0, activeArray.width())
        val cy = (ny * activeArray.height()).toInt().coerceIn(0, activeArray.height())
        val half = (minOf(activeArray.width(), activeArray.height()) * 0.08f).toInt().coerceAtLeast(60)
        val rect = Rect(
            (cx - half).coerceAtLeast(0),
            (cy - half).coerceAtLeast(0),
            (cx + half).coerceAtMost(activeArray.width()),
            (cy + half).coerceAtMost(activeArray.height())
        )
        val metering = MeteringRectangle(rect, MeteringRectangle.METERING_WEIGHT_MAX - 1)

        runCatching {
            if (maxAfRegions > 0) {
                builder.set(CaptureRequest.CONTROL_AF_REGIONS, arrayOf(metering))
                builder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_AUTO)
                builder.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_START)
            }
            if (maxAeRegions > 0) {
                builder.set(CaptureRequest.CONTROL_AE_REGIONS, arrayOf(metering))
            }
            session.capture(builder.build(), null, bgHandler)
            builder.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_IDLE)
            builder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
            session.setRepeatingRequest(builder.build(), null, bgHandler)
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 88 && grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            openCameraIfReady()
        } else {
            topStatusText.text = "未授予摄像头权限，请在系统设置中开启摄像头访问"
        }
    }

    override fun onResume() {
        super.onResume()
        bgThread = HandlerThread("TunaCamera").also { it.start(); bgHandler = Handler(it.looper) }
        if (textureView.isAvailable) {
            openCameraIfReady()
        }
    }

    override fun onPause() {
        stopSending()
        closeCamera()
        bgThread?.quitSafely()
        bgThread = null
        bgHandler = null
        super.onPause()
    }

    override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
        openCameraIfReady()
    }

    override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) {
        configureTransform(width, height)
    }

    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
        closeCamera()
        return true
    }

    private lateinit var shareButton: Button
    private var owner: Any? = null
    private var nextFrame = 0L
    private val encoding = java.util.concurrent.atomic.AtomicBoolean()

    private fun stopSending() {
        val token = owner ?: return
        owner = null
        shareButton.text = "开始发送"
        MediaBridgeManager.stopCamera(applicationContext, token)
    }

    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) {
        val token = owner ?: return
        val worker = bgHandler ?: return
        val now = android.os.SystemClock.elapsedRealtime()
        if (now < nextFrame || !encoding.compareAndSet(false, true)) return
        nextFrame = now + 125
        val scale = 640.0 / maxOf(textureView.width, textureView.height, 1)
        val bitmap = runCatching {
            textureView.getBitmap((textureView.width * scale).roundToInt().coerceAtLeast(1),
                (textureView.height * scale).roundToInt().coerceAtLeast(1))
        }.getOrNull()
        if (bitmap == null) { encoding.set(false); return }
        if (!worker.post {
            try {
                val ok = runCatching {
                    MediaBridgeManager.sendCamera(token, bitmap.previewJpeg())
                }.getOrDefault(false)
                if (!ok) runOnUiThread {
                    if (owner === token) {
                        stopSending()
                        Toast.makeText(this, "画面发送已中止，请检查连接", Toast.LENGTH_SHORT).show()
                    }
                }
            } finally { bitmap.recycle(); encoding.set(false) }
        }) { bitmap.recycle(); encoding.set(false) }
    }

    private fun reopenCamera() {
        closeCamera()
        openCameraIfReady()
    }

    private fun pickResolutionOptions(chars: CameraCharacteristics): List<Pair<String, Size>> {
        val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
        val all = map?.getOutputSizes(SurfaceTexture::class.java)?.toList().orEmpty()
        if (all.isEmpty()) return listOf("1080P" to Size(1920, 1080))

        val targets = listOf(
            "720P" to Size(1280, 720),
            "1080P" to Size(1920, 1080),
            "4K" to Size(3840, 2160)
        )
        val picked = mutableListOf<Pair<String, Size>>()
        for ((label, target) in targets) {
            val match = all.firstOrNull {
                (it.width == target.width && it.height == target.height) ||
                    (it.width == target.height && it.height == target.width)
            }
            if (match != null) {
                picked.add(label to match)
            }
        }
        if (picked.isEmpty()) {
            val best = all.maxByOrNull { it.width * it.height } ?: Size(1280, 720)
            picked.add("${best.width}×${best.height}" to best)
        }
        return picked
    }

    private val lifetime = CameraLifetime()
    private var ownedSurface: Surface? = null
    private fun openCameraIfReady() {
        if (ownedSurface != null) return
        try { openPreview() } catch (_: Exception) { closeCamera() }
    }
    private fun openPreview() {
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) return
        val st = textureView.surfaceTexture ?: return
        if (cameraDevice != null) return

        val mgr = getSystemService(CAMERA_SERVICE) as CameraManager
        val targetFacing = if (useFront) CameraCharacteristics.LENS_FACING_FRONT else CameraCharacteristics.LENS_FACING_BACK
        val camId = mgr.cameraIdList.firstOrNull {
            mgr.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == targetFacing
        } ?: mgr.cameraIdList.firstOrNull() ?: return

        val chars = mgr.getCameraCharacteristics(camId)
        currentCharacteristics = chars
        hasFlash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true

        // 读取分辨率档位
        supportedResOptions = pickResolutionOptions(chars)
        selectedResIndex = selectedResIndex.coerceIn(0, supportedResOptions.lastIndex)
        val (resLabel, chosenSize) = supportedResOptions[selectedResIndex]
        activePreviewSize = chosenSize
        st.setDefaultBufferSize(chosenSize.width, chosenSize.height)

        // 读取变焦范围
        if (Build.VERSION.SDK_INT >= 30) {
            val zr: Range<Float>? = chars.get(CameraCharacteristics.CONTROL_ZOOM_RATIO_RANGE)
            minZoom = zr?.lower ?: 1.0f
            maxZoom = (zr?.upper ?: 1.0f).coerceAtLeast(minZoom)
        } else {
            minZoom = 1.0f
            maxZoom = (chars.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1.0f).coerceAtLeast(1.0f)
        }
        currentZoom = 1.0f.coerceIn(minZoom, maxZoom)

        // 读取曝光补偿范围
        val aeRange = chars.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_RANGE)
        val aeStep = chars.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_STEP)
        evMin = aeRange?.lower ?: 0
        evMax = aeRange?.upper ?: 0
        evStep = aeStep?.toFloat() ?: 0.33f
        currentEv = 0.coerceIn(evMin, evMax)

        runOnUiThread {
            resBtn.text = resLabel
            zoomLabel.text = "变焦 ${String.format("%.1fx", currentZoom)}"
            zoomSeek.isEnabled = maxZoom > minZoom
            zoomSeek.progress = 0
            rebuildZoomQuickButtons()

            evSeek.isEnabled = evMax > evMin
            evSeek.max = (evMax - evMin).coerceAtLeast(1)
            evSeek.progress = (currentEv - evMin).coerceAtLeast(0)
            evLabel.text = "曝光 +0.0"
            updateMirrorAndRotateButtons()
            configureTransform(textureView.width, textureView.height)
        }

        val ticket = lifetime.next()
        val previewSurface = Surface(st)
        ownedSurface = previewSurface
        runCatching {
            mgr.openCamera(camId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    lifetime.guard(ticket,{camera.close()},::closeCamera) {
                    cameraDevice = camera
                    val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                        addTarget(previewSurface)
                        set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
                        set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
                    }
                    previewRequestBuilder = req
                    @Suppress("DEPRECATION")
                    camera.createCaptureSession(listOf(previewSurface), object : CameraCaptureSession.StateCallback() {
                        override fun onConfigured(session: CameraCaptureSession) {
                            lifetime.guard(ticket,{session.close()},::closeCamera) {
                            captureSession = session
                            configureRepeating()
                            runOnUiThread {
                                val lens = if (useFront) "前置" else "后置"
                                topStatusText.text = "$lens · ${chosenSize.width}×${chosenSize.height} @ ${targetFps}fps · 本机预览"
                            }
                        }
                        }
                        override fun onConfigureFailed(session: CameraCaptureSession) {
                            runCatching { session.close() }
                            lifetime.guard(ticket,{},::closeCamera,::closeCamera)
                        }
                    }, bgHandler)
                    }
                }
                override fun onDisconnected(camera: CameraDevice) {
                    runCatching { camera.close() }
                    lifetime.guard(ticket,{},::closeCamera,::closeCamera)
                }
                override fun onError(camera: CameraDevice, error: Int) = onDisconnected(camera)
            }, bgHandler)
        }.onFailure { closeCamera() }
    }

    private fun configureTransform(viewWidth: Int, viewHeight: Int) {
        if (viewWidth <= 0 || viewHeight <= 0) return
        val matrix = Matrix()
        val viewRect = RectF(0f, 0f, viewWidth.toFloat(), viewHeight.toFloat())
        val bufferRect = RectF(0f, 0f, activePreviewSize.height.toFloat(), activePreviewSize.width.toFloat())
        val centerX = viewRect.centerX()
        val centerY = viewRect.centerY()

        val displayRot = if (Build.VERSION.SDK_INT >= 30) {
            display?.rotation ?: Surface.ROTATION_0
        } else {
            @Suppress("DEPRECATION")
            windowManager.defaultDisplay.rotation
        }
        val baseRotDeg = when (displayRot) {
            Surface.ROTATION_90 -> 270
            Surface.ROTATION_180 -> 180
            Surface.ROTATION_270 -> 90
            else -> 0
        }

        if (displayRot == Surface.ROTATION_90 || displayRot == Surface.ROTATION_270) {
            bufferRect.offset(centerX - bufferRect.centerX(), centerY - bufferRect.centerY())
            matrix.setRectToRect(viewRect, bufferRect, Matrix.ScaleToFit.FILL)
            val scale = maxOf(
                viewHeight.toFloat() / activePreviewSize.height,
                viewWidth.toFloat() / activePreviewSize.width
            )
            matrix.postScale(scale, scale, centerX, centerY)
            matrix.postRotate(baseRotDeg.toFloat(), centerX, centerY)
        } else if (displayRot == Surface.ROTATION_180) {
            matrix.postRotate(180f, centerX, centerY)
        }

        if (userRotationDeg != 0) {
            matrix.postRotate(userRotationDeg.toFloat(), centerX, centerY)
        }
        if (mirrorPreview) {
            matrix.postScale(-1f, 1f, centerX, centerY)
        }
        textureView.setTransform(matrix)
    }

    private fun closeCamera() {
        lifetime.next()
        runCatching { ownedSurface?.release() }
        ownedSurface = null
        runCatching { captureSession?.close() }
        captureSession = null
        previewRequestBuilder = null
        runCatching { cameraDevice?.close() }
        cameraDevice = null
    }

    /** 黄色聚焦动画框 */
    private inner class FocusBoxOverlay : View(this@CameraBridgeActivity) {
        private var fx = -1f
        private var fy = -1f
        private var alphaProgress = 0f
        private var boxScale = 1.3f
        private val hideRunnable = Runnable {
            fx = -1f
            fy = -1f
            invalidate()
        }
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = dp(2).toFloat()
            color = Color.parseColor("#FACC15")
        }

        fun showAt(x: Float, y: Float) {
            fx = x
            fy = y
            alphaProgress = 1f
            boxScale = 1.35f
            mainHandler.removeCallbacks(hideRunnable)
            invalidate()
            mainHandler.postDelayed({
                boxScale = 1.0f
                invalidate()
            }, 90)
            mainHandler.postDelayed(hideRunnable, 1200)
        }

        override fun onDraw(canvas: Canvas) {
            if (fx < 0f || fy < 0f) return
            val half = dp(34) * boxScale
            paint.alpha = (255 * alphaProgress).toInt().coerceIn(0, 255)
            canvas.drawRect(fx - half, fy - half, fx + half, fy + half, paint)
            // 四边中点刻度线
            val tick = dp(6).toFloat()
            canvas.drawLine(fx, fy - half, fx, fy - half + tick, paint)
            canvas.drawLine(fx, fy + half, fx, fy + half - tick, paint)
            canvas.drawLine(fx - half, fy, fx - half + tick, fy, paint)
            canvas.drawLine(fx + half, fy, fx + half - tick, fy, paint)
        }
    }
}
