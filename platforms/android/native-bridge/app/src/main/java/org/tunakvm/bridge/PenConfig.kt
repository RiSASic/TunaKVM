package org.tunakvm.bridge

import android.content.Context
import kotlin.math.pow

/**
 * 持久化数位笔压感曲线与按键配置（供 PenSettingsActivity、数位屏与数位板共享）。
 */
data class PenProfile(
    val curvePreset: String = "linear", // linear | soft | hard | custom
    val controlX: Float = 0.5f,         // 二次贝塞尔控制点 X (0.05..0.95)
    val controlY: Float = 0.5f,         // 二次贝塞尔控制点 Y (0.05..0.95)
    val minPressure: Float = 0.02f,     // 最小起笔压力
    val maxPressure: Float = 1.0f,      // 最大压力阈值
    val sensitivity: Float = 1.0f,      // 压感灵敏度 (0.5..2.0)
    val windowsInkEnabled: Boolean = true,
    val mouseMode: Boolean = false,
    val tipAction: String = "click",    // click | disabled
    val sideButton1: String = "right_click",
    val sideButton2: String = "eraser",
    val hoverEnabled: Boolean = true,
    val tiltEnabled: Boolean = true,
    val rotationEnabled: Boolean = true,
    val mappingMode: String = "fullscreen" // fullscreen | region
) {
    /** 将硬件原始压感 [0,1] 通过起笔阈值、最大阈值、灵敏度与贝塞尔曲线映射为输出压感 [0,1]。 */
    fun mapPressure(raw: Float): Float {
        if (tipAction == "disabled") return 0f
        val clampedRaw = raw.coerceIn(0f, 1f)
        if (clampedRaw <= minPressure) return 0f
        val span = (maxPressure - minPressure).coerceAtLeast(0.05f)
        val norm = ((clampedRaw - minPressure) / span * sensitivity).coerceIn(0f, 1f)
        val curved = when (curvePreset) {
            "soft" -> norm.toDouble().pow(0.62).toFloat()
            "hard" -> norm.toDouble().pow(1.65).toFloat()
            "custom" -> {
                // 二次贝塞尔曲线 B(t) = (1-t)^2*0 + 2(1-t)t*P1 + t^2*1
                val t = norm
                val omt = 1f - t
                (2f * omt * t * controlY + t * t).coerceIn(0f, 1f)
            }
            else -> norm
        }
        return curved.coerceIn(0f, 1f)
    }
}

object PenConfigStore {
    private const val PREF = "tunakvm_pen_profile_v3"

    fun load(ctx: Context): PenProfile {
        val p = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
        return PenProfile(
            curvePreset = p.getString("curvePreset", "linear") ?: "linear",
            controlX = p.getFloat("controlX", 0.5f),
            controlY = p.getFloat("controlY", 0.5f),
            minPressure = p.getFloat("minPressure", 0.02f),
            maxPressure = p.getFloat("maxPressure", 1.0f),
            sensitivity = p.getFloat("sensitivity", 1.0f),
            windowsInkEnabled = p.getBoolean("windowsInkEnabled", true),
            mouseMode = p.getBoolean("mouseMode", false),
            tipAction = p.getString("tipAction", "click") ?: "click",
            sideButton1 = p.getString("sideButton1", "right_click") ?: "right_click",
            sideButton2 = p.getString("sideButton2", "eraser") ?: "eraser",
            hoverEnabled = p.getBoolean("hoverEnabled", true),
            tiltEnabled = p.getBoolean("tiltEnabled", true),
            rotationEnabled = p.getBoolean("rotationEnabled", true),
            mappingMode = p.getString("mappingMode", "fullscreen") ?: "fullscreen"
        )
    }

    fun save(ctx: Context, profile: PenProfile) {
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).edit()
            .putString("curvePreset", profile.curvePreset)
            .putFloat("controlX", profile.controlX)
            .putFloat("controlY", profile.controlY)
            .putFloat("minPressure", profile.minPressure)
            .putFloat("maxPressure", profile.maxPressure)
            .putFloat("sensitivity", profile.sensitivity)
            .putBoolean("windowsInkEnabled", profile.windowsInkEnabled)
            .putBoolean("mouseMode", profile.mouseMode)
            .putString("tipAction", profile.tipAction)
            .putString("sideButton1", profile.sideButton1)
            .putString("sideButton2", profile.sideButton2)
            .putBoolean("hoverEnabled", profile.hoverEnabled)
            .putBoolean("tiltEnabled", profile.tiltEnabled)
            .putBoolean("rotationEnabled", profile.rotationEnabled)
            .putString("mappingMode", profile.mappingMode)
            .apply()
    }
}
