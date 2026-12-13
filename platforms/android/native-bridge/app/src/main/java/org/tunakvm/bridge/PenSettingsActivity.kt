package org.tunakvm.bridge

import android.app.Activity
import android.content.Context
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.*
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin

/**
 * 独立数位笔设置中心（参考 GAOMON 数位板驱动交互层次）：
 * - 左侧：压力曲线图（可拖动控制点、线性/轻压/重压/自定义预设、起笔/最大压力与灵敏度）
 * - 右侧：实时压力测试画布（压感粗细、实时压力数值与进度条、倾斜/悬停/橡皮擦状态检测）
 * - 下方：笔尖与按键（Windows Ink、鼠标模式、笔尖行为、侧键、倾斜/悬停/旋转）与工作区映射
 */
class PenSettingsActivity : Activity() {
    private var profile = PenProfile()
    private lateinit var curveView: PressureCurveView
    private lateinit var testCanvas: PressureTestCanvas
    private lateinit var telemetryText: TextView
    private lateinit var pressureBar: ProgressBar

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        profile = PenConfigStore.load(this)
        setContentView(buildUi())
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun cardBg(fill: String = "#FFFFFF", stroke: String = "#E2E6EC", r: Int = 12) =
        GradientDrawable().apply {
            setColor(Color.parseColor(fill))
            cornerRadius = dp(r).toFloat()
            setStroke(dp(1), Color.parseColor(stroke))
        }

    private fun saveAndSync() {
        PenConfigStore.save(this, profile)
        curveView.profile = profile
        curveView.invalidate()
        testCanvas.profile = profile
    }

    private fun buildUi(): View {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#F5F6F8"))
        }

        // 顶部栏
        val header = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.WHITE)
            setPadding(dp(16), dp(12), dp(16), dp(12))
        }
        val backBtn = Button(this).apply {
            text = "返回"
            setTextColor(Color.parseColor("#111827"))
            background = cardBg("#F1F3F6", "#D8DEE6", 8)
            setOnClickListener { finish() }
        }
        val title = TextView(this).apply {
            text = "数位笔设置中心"
            textSize = 17f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(Color.parseColor("#111827"))
            setPadding(dp(12), 0, 0, 0)
        }
        val resetBtn = Button(this).apply {
            text = "恢复默认"
            setTextColor(Color.parseColor("#2563EB"))
            background = cardBg("#EFF6FF", "#BFDBFE", 8)
            setOnClickListener {
                profile = PenProfile()
                saveAndSync()
                testCanvas.clear()
                recreate()
            }
        }
        header.addView(backBtn, LinearLayout.LayoutParams(dp(72), dp(36)))
        header.addView(title, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        header.addView(resetBtn, LinearLayout.LayoutParams(dp(92), dp(36)))
        root.addView(header)

        val scroll = ScrollView(this)
        val body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(24))
        }

        // 主体双栏（平板横屏并排，窄屏上下）
        val wide = resources.configuration.screenWidthDp >= 720
        val topRow = LinearLayout(this).apply {
            orientation = if (wide) LinearLayout.HORIZONTAL else LinearLayout.VERTICAL
        }

        // 左卡：压力曲线
        val curveCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = cardBg()
            setPadding(dp(14), dp(14), dp(14), dp(14))
        }
        curveCard.addView(sectionTitle("压力曲线（拖动蓝色控制点自定义）"))

        val presetRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        listOf("linear" to "线性", "soft" to "轻压", "hard" to "重压", "custom" to "自定义").forEach { (key, label) ->
            val b = Button(this).apply {
                text = label
                textSize = 12f
                val active = profile.curvePreset == key
                setTextColor(if (active) Color.WHITE else Color.parseColor("#374151"))
                background = cardBg(if (active) "#2563EB" else "#F1F3F6", "#D8DEE6", 8)
                setOnClickListener {
                    profile = profile.copy(
                        curvePreset = key,
                        controlY = when (key) {
                            "soft" -> 0.78f
                            "hard" -> 0.22f
                            "linear" -> 0.5f
                            else -> profile.controlY
                        }
                    )
                    saveAndSync()
                }
            }
            presetRow.addView(b, LinearLayout.LayoutParams(0, dp(34), 1f).apply { rightMargin = dp(6) })
        }
        curveCard.addView(presetRow, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(10) })

        curveView = PressureCurveView(this, profile) { cx, cy ->
            profile = profile.copy(curvePreset = "custom", controlX = cx, controlY = cy)
            saveAndSync()
        }
        curveCard.addView(curveView, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(210)).apply { bottomMargin = dp(10) })

        curveCard.addView(sliderRow("最小起笔压力", (profile.minPressure * 100).toInt(), 40) { v ->
            profile = profile.copy(minPressure = v / 100f)
            saveAndSync()
        })
        curveCard.addView(sliderRow("最大压力阈值", (profile.maxPressure * 100).toInt(), 100) { v ->
            profile = profile.copy(maxPressure = (v.coerceAtLeast(30)) / 100f)
            saveAndSync()
        })
        curveCard.addView(sliderRow("压感灵敏度", (profile.sensitivity * 50).toInt(), 100) { v ->
            profile = profile.copy(sensitivity = (v.coerceAtLeast(25)) / 50f)
            saveAndSync()
        })

        // 右卡：压力测试区
        val testCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = cardBg()
            setPadding(dp(14), dp(14), dp(14), dp(14))
        }
        val testHeader = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        testHeader.addView(sectionTitle("实时压力与倾斜测试区"), LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        val clearBtn = Button(this).apply {
            text = "清除画布"
            textSize = 12f
            setTextColor(Color.parseColor("#374151"))
            background = cardBg("#F1F3F6", "#D8DEE6", 8)
            setOnClickListener { testCanvas.clear() }
        }
        testHeader.addView(clearBtn, LinearLayout.LayoutParams(dp(84), dp(32)))
        testCard.addView(testHeader)

        telemetryText = TextView(this).apply {
            text = "压感: 0% · 倾斜: (0°, 0°) · 悬停: 否 · 橡皮擦: 否"
            textSize = 12f
            setTextColor(Color.parseColor("#4B5563"))
            setPadding(0, dp(6), 0, dp(6))
        }
        testCard.addView(telemetryText)

        pressureBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 1000
            progress = 0
        }
        testCard.addView(pressureBar, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(10)).apply { bottomMargin = dp(8) })

        testCanvas = PressureTestCanvas(this, profile) { mapped, raw, tx, ty, hover, eraser ->
            pressureBar.progress = (mapped * 1000).toInt().coerceIn(0, 1000)
            telemetryText.text = String.format(
                "输出压感: %d%% (原始 %.2f) · 倾斜: (%+.0f°, %+.0f°) · 悬停: %s · 橡皮擦: %s",
                (mapped * 100).toInt(), raw, tx, ty,
                if (hover) "是" else "否",
                if (eraser) "是" else "否"
            )
        }
        testCard.addView(testCanvas, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(270)))

        if (wide) {
            topRow.addView(curveCard, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply { rightMargin = dp(12) })
            topRow.addView(testCard, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        } else {
            topRow.addView(curveCard, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(12) })
            topRow.addView(testCard, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
        body.addView(topRow)

        // 下卡：笔尖、按键与设备映射
        val optCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = cardBg()
            setPadding(dp(14), dp(14), dp(14), dp(14))
        }
        optCard.addView(sectionTitle("笔尖、按键与工作区域配置"))
        optCard.addView(switchRow("启用 Windows Ink（推荐用于 Krita / OneNote / WPS 压感）", profile.windowsInkEnabled) {
            profile = profile.copy(windowsInkEnabled = it); saveAndSync()
        })
        optCard.addView(switchRow("鼠标模式（相对位移，不强制绝对坐标映射）", profile.mouseMode) {
            profile = profile.copy(mouseMode = it); saveAndSync()
        })
        optCard.addView(switchRow("启用悬停检测（Hover & 笔尖距离）", profile.hoverEnabled) {
            profile = profile.copy(hoverEnabled = it); saveAndSync()
        })
        optCard.addView(switchRow("启用笔身倾斜（Tilt X / Y）", profile.tiltEnabled) {
            profile = profile.copy(tiltEnabled = it); saveAndSync()
        })
        optCard.addView(switchRow("启用笔尖禁用保护（仅悬停不点击）", profile.tipAction == "disabled") {
            profile = profile.copy(tipAction = if (it) "disabled" else "click"); saveAndSync()
        })
        optCard.addView(switchRow("全屏绝对映射（关闭则使用自定义屏幕区域映射）", profile.mappingMode == "fullscreen") {
            profile = profile.copy(mappingMode = if (it) "fullscreen" else "region"); saveAndSync()
        })

        body.addView(optCard, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(12) })
        scroll.addView(body)
        root.addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        return root
    }

    private fun sectionTitle(text: String) = TextView(this).apply {
        this.text = text
        textSize = 14f
        typeface = Typeface.DEFAULT_BOLD
        setTextColor(Color.parseColor("#111827"))
        setPadding(0, 0, 0, dp(8))
    }

    private fun sliderRow(label: String, initial: Int, maxVal: Int, onChange: (Int) -> Unit): View {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(4), 0, dp(4))
        }
        val tv = TextView(this).apply {
            text = "$label ($initial)"
            textSize = 12f
            setTextColor(Color.parseColor("#374151"))
        }
        val sb = SeekBar(this).apply {
            max = maxVal
            progress = initial.coerceIn(0, maxVal)
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(s: SeekBar?, p: Int, fromUser: Boolean) {
                    tv.text = "$label ($p)"
                    if (fromUser) onChange(p)
                }
                override fun onStartTrackingTouch(s: SeekBar?) {}
                override fun onStopTrackingTouch(s: SeekBar?) {}
            })
        }
        row.addView(tv, LinearLayout.LayoutParams(dp(120), LinearLayout.LayoutParams.WRAP_CONTENT))
        row.addView(sb, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        return row
    }

    private fun switchRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit): View {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(6), 0, dp(6))
        }
        val tv = TextView(this).apply {
            text = label
            textSize = 13f
            setTextColor(Color.parseColor("#1F2937"))
        }
        val sw = Switch(this).apply {
            isChecked = checked
            setOnCheckedChangeListener { _, isChecked -> onChange(isChecked) }
        }
        row.addView(tv, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(sw)
        return row
    }
}

private class PressureCurveView(
    ctx: Context,
    var profile: PenProfile,
    private val onDragControl: (Float, Float) -> Unit
) : View(ctx) {
    private val gridPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor("#E5E7EB")
        strokeWidth = 2f
    }
    private val curvePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor("#2563EB")
        strokeWidth = 5f
        style = Paint.Style.STROKE
    }
    private val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor("#2563EB")
        style = Paint.Style.FILL
    }
    private val pad = 24f

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        canvas.drawColor(Color.parseColor("#F9FAFB"))
        val w = (width - pad * 2).coerceAtLeast(10f)
        val h = (height - pad * 2).coerceAtLeast(10f)
        for (i in 0..4) {
            val gx = pad + w * i / 4f
            val gy = pad + h * i / 4f
            canvas.drawLine(gx, pad, gx, pad + h, gridPaint)
            canvas.drawLine(pad, gy, pad + w, gy, gridPaint)
        }
        val path = Path()
        for (i in 0..40) {
            val xNorm = i / 40f
            val yNorm = profile.mapPressure(xNorm)
            val px = pad + xNorm * w
            val py = pad + (1f - yNorm) * h
            if (i == 0) path.moveTo(px, py) else path.lineTo(px, py)
        }
        canvas.drawPath(path, curvePaint)
        val cx = pad + profile.controlX * w
        val cy = pad + (1f - profile.controlY) * h
        canvas.drawCircle(cx, cy, 14f, dotPaint)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val w = (width - pad * 2).coerceAtLeast(10f)
        val h = (height - pad * 2).coerceAtLeast(10f)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                val cx = ((event.x - pad) / w).coerceIn(0.05f, 0.95f)
                val cy = (1f - (event.y - pad) / h).coerceIn(0.05f, 0.95f)
                onDragControl(cx, cy)
                return true
            }
        }
        return super.onTouchEvent(event)
    }
}

private class PressureTestCanvas(
    ctx: Context,
    var profile: PenProfile,
    private val onTelemetry: (Float, Float, Float, Float, Boolean, Boolean) -> Unit
) : View(ctx) {
    private data class Seg(val x0: Float, val y0: Float, val x1: Float, val y1: Float, val width: Float, val eraser: Boolean)
    private val segments = mutableListOf<Seg>()
    private var lastX = -1f
    private var lastY = -1f
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        strokeCap = Paint.Cap.ROUND
        style = Paint.Style.STROKE
    }

    fun clear() {
        segments.clear()
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        canvas.drawColor(Color.parseColor("#FFFFFF"))
        for (s in segments) {
            strokePaint.color = if (s.eraser) Color.parseColor("#F59E0B") else Color.parseColor("#111827")
            strokePaint.strokeWidth = s.width
            canvas.drawLine(s.x0, s.y0, s.x1, s.y1, strokePaint)
        }
    }

    private fun extractTilt(e: MotionEvent): Pair<Float, Float> {
        val tiltRad = e.getAxisValue(MotionEvent.AXIS_TILT)
        val orient = e.getAxisValue(MotionEvent.AXIS_ORIENTATION)
        val deg = Math.toDegrees(tiltRad.toDouble()).toFloat()
        return Pair(deg * sin(orient.toDouble()).toFloat(), deg * cos(orient.toDouble()).toFloat())
    }

    override fun onHoverEvent(event: MotionEvent): Boolean {
        val (tx, ty) = extractTilt(event)
        val eraser = event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER
        onTelemetry(0f, 0f, tx, ty, event.actionMasked != MotionEvent.ACTION_HOVER_EXIT, eraser)
        return true
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val raw = event.pressure.coerceIn(0f, 1f)
        val mapped = profile.mapPressure(raw)
        val (tx, ty) = extractTilt(event)
        val eraser = event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER
        onTelemetry(mapped, raw, tx, ty, false, eraser)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                lastX = event.x
                lastY = event.y
            }
            MotionEvent.ACTION_MOVE -> {
                if (lastX >= 0f && hypot((event.x - lastX).toDouble(), (event.y - lastY).toDouble()) >= 1.5) {
                    val w = (2f + mapped * 22f).coerceIn(1.5f, 28f)
                    segments.add(Seg(lastX, lastY, event.x, event.y, w, eraser))
                    lastX = event.x
                    lastY = event.y
                    invalidate()
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                lastX = -1f
                lastY = -1f
                onTelemetry(0f, 0f, tx, ty, false, eraser)
            }
        }
        return true
    }
}
