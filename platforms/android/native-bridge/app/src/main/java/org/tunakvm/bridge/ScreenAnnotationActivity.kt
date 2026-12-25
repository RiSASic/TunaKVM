package org.tunakvm.bridge

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.Environment
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.util.UUID
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.sin

/**
 * 独立屏幕批注工作空间（参考腾讯会议屏幕批注，独立于数位屏）：
 * - 工具：自由画笔、荧光笔、激光指示、直线、箭头、矩形、圆形、文字、橡皮擦、撤销、重做、清空、保存截图
 * - 双状态：批注优先（AnnotateFirst）vs 操作优先（InteractFirst，穿透恢复底层远控鼠标）
 * - 通过独立预览流向已配对的目标电脑发送批注画布，并在退出时选择保留/清除/保存截图
 */
class ScreenAnnotationActivity : Activity(), NativeBridge.Callback {
    enum class Tool(val label: String, val wire: String) {
        FREEHAND("画笔", "freehand"),
        HIGHLIGHTER("荧光笔", "highlighter"),
        LASER("激光", "laser"),
        LINE("直线", "line"),
        ARROW("箭头", "arrow"),
        RECT("矩形", "rectangle"),
        CIRCLE("圆形", "circle"),
        TEXT("文字", "text"),
        ERASER("橡皮", "eraser")
    }

    private var client = 0L
    private var hostAlias = ""
    private var hostAddress = ""
    private var hostCert = ""
    private var annotateFirst = true
    private var overlayVisible = true
    private var currentTool = Tool.FREEHAND
    private var currentColor = Color.parseColor("#EF4444")
    private var currentWidth = 6f
    private var currentAlpha = 1.0f

    private lateinit var statusLabel: TextView
    private lateinit var modeBtn: Button
    private lateinit var visBtn: Button
    private lateinit var canvasView: AnnotationCanvasView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "目标电脑" }
        hostAddress = intent.getStringExtra("host_address").orEmpty()
        hostCert = intent.getStringExtra("host_cert").orEmpty()
        setContentView(buildUi())
        connectHost()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun pill(fill: Int, stroke: Int = Color.TRANSPARENT, r: Int = 8) = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(r).toFloat()
        if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
    }

    private fun buildUi(): View {
        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.parseColor("#0F172A"))
        }

        canvasView = AnnotationCanvasView(
            this,
            onInteractPointer = { dx, dy, buttons ->
                if (client != 0L) {
                    val f = JSONObject().put("type", "INPUT_POINTER").put("dx", dx).put("dy", dy)
                        .put("buttons", buttons).put("wheel", JSONArray().put(0.0).put(0.0))
                    runCatching { NativeBridge.sendInput(client, f.toString()) }
                }
            },
            onRequestText = { nx, ny -> promptTextAnnotation(nx, ny) }
        )
        root.addView(canvasView, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))

        // 顶部紧凑批注工具栏
        val topBar = HorizontalScrollView(this).apply {
            setBackgroundColor(Color.parseColor("#E6161920"))
            setPadding(dp(10), dp(8), dp(10), dp(8))
        }
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }

        statusLabel = TextView(this).apply {
            text = "批注 · $hostAlias"
            setTextColor(Color.WHITE)
            textSize = 12f
            typeface = Typeface.DEFAULT_BOLD
            setPadding(0, 0, dp(10), 0)
        }
        row.addView(statusLabel)

        modeBtn = makeBtn("批注优先", true) {
            annotateFirst = !annotateFirst
            canvasView.annotateFirst = annotateFirst
            syncTools()
            modeBtn.text = if (annotateFirst) "批注优先" else "操作优先"
            modeBtn.background = pill(if (annotateFirst) Color.parseColor("#2563EB") else Color.parseColor("#10B981"))
        }
        row.addView(modeBtn, btnLp())
        lateinit var share: Button
        share = makeBtn("共享画布", false) {
            sharing = !sharing
            share.text = if (sharing) "停止共享" else "共享画布"
            syncTools()
        }
        row.addView(share, btnLp())

        Tool.values().forEach { tool ->
            val b = makeBtn(tool.label, tool == currentTool) {
                currentTool = tool
                canvasView.tool = tool
                Toast.makeText(this, "已切换：${tool.label}", Toast.LENGTH_SHORT).show()
            }
            row.addView(b, btnLp())
        }

        // 颜色快速点选
        listOf("#EF4444", "#2563EB", "#10B981", "#F59E0B", "#FFFFFF").forEach { hex ->
            val swatch = View(this).apply {
                background = pill(Color.parseColor(hex), Color.parseColor("#64748B"), 12)
                setOnClickListener {
                    currentColor = Color.parseColor(hex)
                    canvasView.strokeColor = currentColor
                }
            }
            row.addView(swatch, LinearLayout.LayoutParams(dp(24), dp(24)).apply { rightMargin = dp(6) })
        }

        row.addView(makeBtn("撤销", false) {
            canvasView.undo()
        }, btnLp())
        row.addView(makeBtn("重做", false) {
            canvasView.redo()
        }, btnLp())
        row.addView(makeBtn("清空", false) {
            canvasView.clearAll()
        }, btnLp())

        visBtn = makeBtn("隐藏批注", false) {
            overlayVisible = !overlayVisible
            canvasView.overlayVisible = overlayVisible
            canvasView.invalidate()
            visBtn.text = if (overlayVisible) "隐藏批注" else "显示批注"
        }
        row.addView(visBtn, btnLp())

        row.addView(makeBtn("保存截图", false) { saveSnapshot() }, btnLp())
        row.addView(makeBtn("结束批注", false) { confirmExit() }, btnLp())

        topBar.addView(row)
        root.addView(topBar, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.TOP))
        return root
    }

    private fun btnLp() = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(34)).apply {
        rightMargin = dp(6)
    }

    private fun makeBtn(label: String, primary: Boolean, onClick: () -> Unit) = Button(this).apply {
        text = label
        textSize = 11f
        isAllCaps = false
        setTextColor(Color.WHITE)
        background = pill(if (primary) Color.parseColor("#2563EB") else Color.parseColor("#334155"))
        setPadding(dp(10), 0, dp(10), 0)
        setOnClickListener { onClick() }
    }

    private fun promptTextAnnotation(nx: Float, ny: Float) {
        val input = EditText(this).apply { hint = "输入批注文字" }
        AlertDialog.Builder(this)
            .setTitle("添加文字批注")
            .setView(input)
            .setPositiveButton("确定") { _, _ ->
                val txt = input.text.toString().trim()
                if (txt.isNotEmpty()) {
                    canvasView.addTextItem(nx, ny, txt)
                }
            }
            .setNegativeButton("取消", null)
            .show()
    }

    private fun saveSnapshot() {
        runCatching {
            val bmp = Bitmap.createBitmap(canvasView.width.coerceAtLeast(1), canvasView.height.coerceAtLeast(1), Bitmap.Config.ARGB_8888)
            val c = Canvas(bmp)
            canvasView.draw(c)
            val dir = getExternalFilesDir(Environment.DIRECTORY_PICTURES) ?: filesDir
            dir.mkdirs()
            val out = File(dir, "tunakvm_annotation_${System.currentTimeMillis()}.png")
            FileOutputStream(out).use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
            Toast.makeText(this, "批注截图已保存：${out.name}", Toast.LENGTH_LONG).show()
        }.onFailure {
            Toast.makeText(this, "保存失败：${it.message}", Toast.LENGTH_SHORT).show()
        }
    }

    private fun confirmExit() {
        AlertDialog.Builder(this)
            .setTitle("结束屏幕批注")
            .setMessage("退出批注模式前请选择批注处理方式：")
            .setPositiveButton("保存截图并退出") { _, _ ->
                saveSnapshot()
                disconnectAndFinish()
            }
            .setNeutralButton("保留当前批注") { _, _ ->
                disconnectAndFinish()
            }
            .setNegativeButton("清除批注并退出") { _, _ ->
                canvasView.clearAll()
                disconnectAndFinish()
            }
            .show()
    }

    private val encoder = java.util.concurrent.Executors.newSingleThreadExecutor()
    private val encoding = java.util.concurrent.atomic.AtomicBoolean()
    private var sharing = false
    @Volatile private var resumed = false
    private val publish = object : Runnable {
        override fun run() {
            val handle = client
            if (!resumed || !sharing || handle == 0L) return
            canvasView.postDelayed(this, 200)
            if (canvasView.width == 0 || canvasView.height == 0 || !encoding.compareAndSet(false, true)) return
            val scale = 800f / maxOf(canvasView.width, canvasView.height)
            val bitmap = Bitmap.createBitmap((canvasView.width * scale).toInt().coerceAtLeast(1),
                (canvasView.height * scale).toInt().coerceAtLeast(1), Bitmap.Config.ARGB_8888)
            Canvas(bitmap).apply {
                drawColor(Color.rgb(15, 23, 42))
                scale(scale, scale)
                canvasView.draw(this)
            }
            encoder.execute {
                try {
                    val frame = runCatching { bitmap.previewJpeg() }.getOrNull()
                    canvasView.post {
                        if (resumed && sharing && handle == client) {
                            val ok = frame != null && runCatching { NativeBridge.sendCamera(handle, frame) }.getOrDefault(false)
                            if (!ok) statusLabel.text = "画布发送失败"
                        }
                    }
                } finally { bitmap.recycle(); encoding.set(false) }
            }
        }
    }
    private fun syncTools() {
        canvasView.removeCallbacks(publish)
        if (client == 0L) return
        runCatching { NativeBridge.requestInputFocus(client, resumed && !annotateFirst) }
        if (resumed && sharing) canvasView.post(publish)
        else runCatching { NativeBridge.sendCamera(client, byteArrayOf()) }
    }
    override fun onResume() { super.onResume(); resumed = true; syncTools() }
    override fun onPause() { resumed = false; syncTools(); super.onPause() }

    private fun connectHost() {
        if (hostAddress.isBlank() || hostCert.isBlank()) {
            statusLabel.text = "批注 · 本地预览模式（未连接远端）"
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
                .put("receive_input_only", true)
                .toString()
            var errMsg: String? = null
            val handle = try {
                FeatureSession.connect(cfg, this)
            } catch (t: Throwable) {
                errMsg = t.message ?: t.javaClass.simpleName
                0L
            }
            if (handle != 0L) {
                runOnUiThread {
                    if (isFinishing || isDestroyed) {
                        Thread { FeatureSession.disconnect(handle) }.start()
                    } else {
                        client = handle
                        syncTools()
                    }
                }
            } else {
                val detail = errMsg?.take(80) ?: "未连接远端"
                runOnUiThread { statusLabel.text = "批注 · 本地预览 ($detail)" }
            }
        }.start()
    }

    private fun disconnectAndFinish() {
        val c = client
        client = 0L
        if (c != 0L) Thread { runCatching { FeatureSession.disconnect(c) } }.start()
        finish()
    }

    override fun onDestroy() {
        val c = client
        client = 0L
        if (c != 0L) Thread { runCatching { FeatureSession.disconnect(c) } }.start()
        canvasView.removeCallbacks(publish)
        encoder.shutdown()
        super.onDestroy()
    }

    override fun onData(mime: String, bytes: ByteArray) {}
    override fun onState(json: String) {
        val event = runCatching { JSONObject(json) }.getOrNull() ?: return
        if (event.optString("event") == "preview.delivery_failed") runOnUiThread {
            if (sharing) statusLabel.text = "画布发送超时，正在重试"
        }
        val state = event.optString("state")
        if (state == "connected" || state == "disconnected") runOnUiThread {
            statusLabel.text = if (state == "connected") "批注已连接 · $hostAlias" else "批注 · 等待重连"
        }
    }
    override fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long) {
        NativeBridge.releaseFrame(token)
    }
}

private class AnnotationCanvasView(
    ctx: Context,
    private val onInteractPointer: (Double, Double, Int) -> Unit,
    private val onRequestText: (Float, Float) -> Unit
) : View(ctx) {
    var tool = ScreenAnnotationActivity.Tool.FREEHAND
    var strokeColor = Color.parseColor("#EF4444")
    var strokeWidth = 6f
    var annotateFirst = true
    var overlayVisible = true

    private data class DrawItem(
        val id: String,
        val tool: ScreenAnnotationActivity.Tool,
        val color: Int,
        val width: Float,
        val points: MutableList<PointF> = mutableListOf(),
        val text: String? = null
    )

    private val items = mutableListOf<DrawItem>()
    private val redoStack = mutableListOf<DrawItem>()
    private var active: DrawItem? = null
    private var lastInteractX = 0f
    private var lastInteractY = 0f

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    fun undo() {
        if (items.isNotEmpty()) {
            redoStack.add(items.removeAt(items.lastIndex))
            invalidate()
        }
    }

    fun redo() {
        if (redoStack.isNotEmpty()) {
            items.add(redoStack.removeAt(redoStack.lastIndex))
            invalidate()
        }
    }

    fun clearAll() {
        items.clear()
        redoStack.clear()
        active = null
        invalidate()
    }

    fun addTextItem(nx: Float, ny: Float, text: String) {
        val id = UUID.randomUUID().toString().take(12)
        val item = DrawItem(id, ScreenAnnotationActivity.Tool.TEXT, strokeColor, strokeWidth, mutableListOf(PointF(nx * width, ny * height)), text)
        items.add(item)
        redoStack.clear()
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (!overlayVisible) return
        val all = items + listOfNotNull(active)
        for (it in all) {
            if (it.points.isEmpty()) continue
            paint.color = it.color
            paint.style = Paint.Style.STROKE
            paint.alpha = if (it.tool == ScreenAnnotationActivity.Tool.HIGHLIGHTER) 110 else 255
            paint.strokeWidth = when (it.tool) {
                ScreenAnnotationActivity.Tool.HIGHLIGHTER -> it.width * 3.2f
                ScreenAnnotationActivity.Tool.ERASER -> it.width * 3.5f
                else -> it.width
            }
            if (it.tool == ScreenAnnotationActivity.Tool.ERASER) {
                paint.color = Color.parseColor("#0F172A")
            }
            val p0 = it.points.first()
            val p1 = it.points.last()
            when (it.tool) {
                ScreenAnnotationActivity.Tool.FREEHAND,
                ScreenAnnotationActivity.Tool.HIGHLIGHTER,
                ScreenAnnotationActivity.Tool.ERASER,
                ScreenAnnotationActivity.Tool.LASER -> {
                    val path = Path().apply { moveTo(p0.x, p0.y) }
                    for (i in 1 until it.points.size) path.lineTo(it.points[i].x, it.points[i].y)
                    canvas.drawPath(path, paint)
                }
                ScreenAnnotationActivity.Tool.LINE -> canvas.drawLine(p0.x, p0.y, p1.x, p1.y, paint)
                ScreenAnnotationActivity.Tool.ARROW -> {
                    canvas.drawLine(p0.x, p0.y, p1.x, p1.y, paint)
                    val angle = atan2((p1.y - p0.y).toDouble(), (p1.x - p0.x).toDouble())
                    val head = 28.0
                    val xA = (p1.x - head * cos(angle - 0.45)).toFloat()
                    val yA = (p1.y - head * sin(angle - 0.45)).toFloat()
                    val xB = (p1.x - head * cos(angle + 0.45)).toFloat()
                    val yB = (p1.y - head * sin(angle + 0.45)).toFloat()
                    canvas.drawLine(p1.x, p1.y, xA, yA, paint)
                    canvas.drawLine(p1.x, p1.y, xB, yB, paint)
                }
                ScreenAnnotationActivity.Tool.RECT -> canvas.drawRect(p0.x, p0.y, p1.x, p1.y, paint)
                ScreenAnnotationActivity.Tool.CIRCLE -> {
                    val cx = (p0.x + p1.x) / 2f
                    val cy = (p0.y + p1.y) / 2f
                    val rx = kotlin.math.abs(p1.x - p0.x) / 2f
                    val ry = kotlin.math.abs(p1.y - p0.y) / 2f
                    canvas.drawOval(cx - rx, cy - ry, cx + rx, cy + ry, paint)
                }
                ScreenAnnotationActivity.Tool.TEXT -> {
                    paint.style = Paint.Style.FILL
                    paint.textSize = 42f
                    canvas.drawText(it.text.orEmpty(), p0.x, p0.y, paint)
                }
            }
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!annotateFirst) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> { lastInteractX = event.x; lastInteractY = event.y }
                MotionEvent.ACTION_MOVE -> {
                    onInteractPointer((event.x - lastInteractX).toDouble(), (event.y - lastInteractY).toDouble(), 0)
                    lastInteractX = event.x; lastInteractY = event.y
                }
            }
            return true
        }
        val nx = (event.x / width.coerceAtLeast(1)).coerceIn(0f, 1f)
        val ny = (event.y / height.coerceAtLeast(1)).coerceIn(0f, 1f)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (tool == ScreenAnnotationActivity.Tool.TEXT) {
                    onRequestText(nx, ny)
                    return true
                }
                val id = UUID.randomUUID().toString().take(12)
                active = DrawItem(id, tool, strokeColor, strokeWidth, mutableListOf(PointF(event.x, event.y)))
                redoStack.clear()
                invalidate()
            }
            MotionEvent.ACTION_MOVE -> {
                active?.let { cur ->
                    cur.points.add(PointF(event.x, event.y))
                    invalidate()
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                active?.let { cur ->
                    if (cur.tool != ScreenAnnotationActivity.Tool.LASER) {
                        items.add(cur)
                    }
                }
                active = null
                invalidate()
            }
        }
        return true
    }
}
