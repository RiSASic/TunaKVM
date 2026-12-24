package org.tunakvm.bridge

import android.app.KeyguardManager
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import org.json.JSONObject

/** All state, including the readiness ACK, belongs to the accessibility/UI thread. */
internal class EntityInputLease(private val handle: () -> Long) {
    private val main = Handler(Looper.getMainLooper())
    private var epoch = -1L
    private var session = -1L
    private var lastProbe = 0L
    private var expires = 0L
    private var edge = ""
    private var entered = false
    private var foreground = false
    private val timeout = Runnable { release() }

    fun foreground(active: Boolean) {
        foreground = active
        if (!active) release()
    }

    fun release(fraction: Double = -1.0, notify: Boolean = true) {
        main.removeCallbacks(timeout)
        if (epoch < 0) return
        if (notify && handle() != 0L) NativeBridge.inputReply(handle(), session, epoch, 0L, fraction)
        epoch = -1L
        TunaKvmAccessibilityService.instance?.hideCursor()
    }

    fun consume(message: JSONObject): Boolean {
        if (message.optString("state") in listOf("disconnected", "stopped")) release(notify = false)
        if (message.optString("event") != "remote.control") return false
        val packet = message.optJSONObject("payload") ?: return false
        val id = message.optLong("session", -1L)
        val e = packet.optLong("epoch", -1L)
        val kind = packet.optString("type")
        val now = SystemClock.elapsedRealtime()
        val svc = TunaKvmAccessibilityService.instance
        if (kind == "focus" && packet.optBoolean("active")) {
            release(notify = false)
            epoch = e
            session = id
            edge = packet.optString("return_edge")
            entered = false
            lastProbe = 0
            expires = now + 750
            main.postDelayed(timeout, 750)
            if (foreground) svc?.showCursor()
        }
        if (epoch < 0 || e != epoch || id != session) return false
        if (kind == "focus" && !packet.optBoolean("active")) {
            release(notify = false)
            return false
        }
        if (now >= expires || !foreground || svc == null || !svc.cursorReady ||
            !svc.getSystemService(PowerManager::class.java).isInteractive ||
            svc.getSystemService(KeyguardManager::class.java).isKeyguardLocked) {
            release()
            return false
        }
        when (kind) {
            "input_probe" -> {
                val seq = packet.optLong("seq")
                if (seq <= lastProbe) return false
                if (!NativeBridge.inputReply(handle(), session, epoch, seq, -1.0)) {
                    release()
                    return false
                }
                lastProbe = seq
                expires = now + 750
                main.removeCallbacks(timeout)
                main.postDelayed(timeout, 750)
            }
            "place" -> svc.placeAt(packet.optInt("x").toFloat(), packet.optInt("y").toFloat())
            "key" -> {
                if (lastProbe == 0L) return false
                val p = packet.optJSONObject("packet") ?: return false
                svc.acceptPacket(p)
                if (p.optString("kind") == "motion") {
                    val dm = svc.resources.displayMetrics
                    val x = svc.cursorX
                    val y = svc.cursorY
                    val dx = p.optInt("dx")
                    val dy = p.optInt("dy")
                    val outward = when (edge) {
                        "left" -> x <= 1 && dx < 0
                        "right" -> x >= dm.widthPixels - 3 && dx > 0
                        "top" -> y <= 1 && dy < 0
                        "bottom" -> y >= dm.heightPixels - 3 && dy > 0
                        else -> false
                    }
                    if (entered && outward) {
                        val fraction = if (edge == "left" || edge == "right") y / dm.heightPixels else x / dm.widthPixels
                        release(fraction.toDouble().coerceIn(0.0, 1.0))
                    } else if (!outward) entered = true
                }
                return true
            }
        }
        return false
    }
}
