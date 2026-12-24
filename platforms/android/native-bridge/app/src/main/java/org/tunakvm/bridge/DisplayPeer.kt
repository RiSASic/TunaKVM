package org.tunakvm.bridge

import android.content.Context
import android.os.Handler
import android.os.Looper
import org.json.JSONObject
import java.nio.ByteBuffer

/** Main-thread lifetime. Only the active surface receives native frames. */
internal class DisplayPeer private constructor(val cert: String, context: Context) : NativeBridge.Callback {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var sink: NativeBridge.Callback? = null
    private var online = false
    private var displayRequested = false
    private var handle = 0L
    private var spec: String? = null
    private val expire = Runnable { if (current === this && sink == null) close() }

    companion object {
        private var current: DisplayPeer? = null

        fun close() {
            val peer = current ?: return
            current = null
            peer.main.removeCallbacks(peer.expire)
            peer.sink = null
            FeatureSession.disconnect(peer.handle)
            TunaKvmForegroundService.stop(peer.app)
        }

        fun attach(context: Context, cert: String, config: String, callback: NativeBridge.Callback): Long {
            if (current?.cert != cert) close()
            val existing = current
            val peer = existing ?: DisplayPeer(cert, context)
            peer.main.removeCallbacks(peer.expire)
            peer.displayRequested = true
            peer.sink = callback
            if (existing == null) {
                peer.handle = FeatureSession.connect(config, peer)
                check(peer.handle != 0L)
                current = peer
            } else if (peer.online) {
                NativeBridge.requestInputFocus(peer.handle, true)
                callback.onState(JSONObject().put("state","connected").put("resumed",peer.spec != null).toString())
                peer.spec?.let { callback.onState(it) }
            }
            return peer.handle
        }

        fun detach(callback: NativeBridge.Callback, rebuilding: Boolean) {
            val peer = current ?: return
            if (peer.sink !== callback) return
            peer.sink = null
            if (!rebuilding) {
                peer.displayRequested = false
                peer.spec = null
                peer.stopDisplay()
            }
            if (rebuilding) peer.main.postDelayed(peer.expire, 120_000) else close()
        }
    }

    private fun stopDisplay() {
        runCatching { NativeBridge.requestInputFocus(handle, false) }
        runCatching { NativeBridge.setAudio(handle, false, false) }
        runCatching { NativeBridge.requestHostStream(handle, "stop", 640, 480) }
    }

    override fun onState(json: String) {
        main.post {
            if (current !== this) return@post
            val msg = runCatching { JSONObject(json) }.getOrNull() ?: return@post
            when (msg.optString("state")) {
                "connected" -> {
                    online = true
                    if (sink == null) NativeBridge.requestInputFocus(handle, false)
                }
                "disconnected", "stopped" -> { online = false; spec = null }
            }
            when (msg.optString("event")) {
                "video.spec" -> {
                    if (!displayRequested) {
                        stopDisplay()
                        return@post
                    }
                    spec = json
                }
                "video.stopped" -> if (msg.optLong("session") == 0L || spec?.let { JSONObject(it).optLong("session") } == msg.optLong("session")) spec = null
            }
            sink?.onState(json)
        }
    }
    override fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long) {
        val target = sink
        if (target == null) NativeBridge.releaseFrame(token)
        else target.onVideoFrame(buffer, token, mime, ptsUs, flags, session)
    }
    override fun onData(mime: String, bytes: ByteArray) { sink?.onData(mime, bytes) }
}
