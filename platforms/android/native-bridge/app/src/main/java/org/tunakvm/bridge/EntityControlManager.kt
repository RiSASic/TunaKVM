package org.tunakvm.bridge

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Handler
import android.os.Looper
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.util.concurrent.CopyOnWriteArrayList

/** Foreground input receiver. Only a live UI and accessibility service may renew. */
object EntityControlManager : NativeBridge.Callback {
    @Volatile var enabled: Boolean = false
        private set
    @Volatile var connected: Boolean = false
        private set
    @Volatile var hostAlias: String = ""
        private set
    @Volatile var hostFingerprint: String = ""
        private set
    @Volatile var statusMessage: String = "未开启"
        private set
    @Volatile var injectedEvents: Long = 0L
        private set

    private var client: Long = 0L
    private var generation=0L
    private var appContext: Context? = null
    private val input = EntityInputLease { client }
    private val mainHandler = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArrayList<() -> Unit>()

    fun sendText(target:String, text:String):Boolean =
        connected && hostFingerprint==target && client!=0L &&
            NativeBridge.sendClipboard(client,"text/plain",text.toByteArray(Charsets.UTF_8))

    fun addListener(cb: () -> Unit) {
        listeners.addIfAbsent(cb)
    }

    fun removeListener(cb: () -> Unit) {
        listeners.remove(cb)
    }

    private fun notifyChanged() {
        mainHandler.post {
            listeners.forEach { runCatching { it() } }
        }
    }

    @Synchronized
    fun start(context: Context, host: SavedHost): Boolean {
        stop(context)
        if (MediaBridgeManager.isAnyActive()) {
            statusMessage="请先停止独立媒体通道再开启键鼠控制"
            notifyChanged()
            return false
        }
        DisplayPeer.close()
        input.foreground(true)
        val app = context.applicationContext
        appContext = app
        hostAlias = host.alias
        hostFingerprint = host.fingerprint
        injectedEvents = 0L

        val dm = app.resources.displayMetrics
        val cfg = JSONObject()
            .put("identity_dir", HostStore.identityDir(app).absolutePath)
            .put("peer_certificate", host.certPath)
            .put("address", host.address)
            .put("alternatives", HostStore.alternatives(app, host.certPath))
            .put("codecs", JSONArray().put("h264"))
            .put("width", dm.widthPixels.coerceIn(640, 3840))
            .put("height", dm.heightPixels.coerceIn(480, 2160))
            .put("auto_exit_secs", 0)
            .put("receive_input_only", true)
            .put("input_sink", true)

        val handle = runCatching {
            val ticket=generation
            NativeBridge.connect(cfg.toString(), object: NativeBridge.Callback by this {
                override fun onState(json: String) {
                    mainHandler.post { if (ticket==generation && enabled) consumeState(json) }
                }
            })
        }.getOrDefault(0L)

        if (handle == 0L) {
            statusMessage = "启动控制通道失败"
            enabled = false
            notifyChanged()
            return false
        }

        client = handle
        enabled = true
        statusMessage = "正在等待 ${host.alias} 建立控制连接…"
        TunaKvmForegroundService.start(app, host.alias, "允许 ${host.alias} 键鼠控制本平板")
        notifyChanged()
        return true
    }

    @Synchronized
    fun stop(context: Context) {
        generation++
        input.foreground(false)
        val handle = client
        client = 0L
        enabled = false
        connected = false
        statusMessage = "已关闭"
        if (handle != 0L) {
            runCatching { NativeBridge.disconnect(handle) }
        }
        TunaKvmAccessibilityService.instance?.hideCursor()
        if (!MediaBridgeManager.isAnyActive()) {
            TunaKvmForegroundService.stop(context.applicationContext)
        }
        notifyChanged()
    }

    override fun onData(mime: String, bytes: ByteArray) {
        if (mime == "text/plain") {
            val ctx = appContext ?: return
            mainHandler.post {
                runCatching {
                    (ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager)
                        .setPrimaryClip(ClipData.newPlainText("TunaKVM", bytes.toString(Charsets.UTF_8)))
                }
            }
        }
    }

    override fun onState(json: String) {
        mainHandler.post { consumeState(json) }
    }

    private fun consumeState(json: String) {
        if (runCatching { JSONObject(json).optString("event") }.getOrNull()=="clipboard.applied") {
            appContext?.let { android.widget.Toast.makeText(it,"电脑已更新剪贴板",android.widget.Toast.LENGTH_SHORT).show() }
            return
        }
        val obj = runCatching { JSONObject(json) }.getOrNull() ?: return
        val st = obj.optString("state")
        if (st == "connected") {
            connected = true
            statusMessage = "已连接 $hostAlias，可随时滑入鼠标控制本机"
            notifyChanged()
        } else if (st == "disconnected" || st == "stopped") {
            connected = false
            TunaKvmAccessibilityService.instance?.hideCursor()
            statusMessage = if (enabled) "与 $hostAlias 断开，正在自动重连…" else "已关闭"
            notifyChanged()
        }
        if (enabled && input.consume(obj)) injectedEvents++
    }

    override fun onVideoFrame(
        buffer: ByteBuffer,
        token: Long,
        mime: String,
        ptsUs: Long,
        flags: Int,
        session: Long
    ) {
        NativeBridge.releaseFrame(token)
    }
}

/**
 * 独立后台媒体桥接管理器（麦克风发送 / 扬声器接收完全独立启停，支持退到后台继续运行）。
 */
object MediaBridgeManager : NativeBridge.Callback {
    @Volatile var micActive: Boolean = false
        private set
    @Volatile var speakerActive: Boolean = false
        private set
    @Volatile var speakerMuted: Boolean = false
        private set
    @Volatile var targetAlias: String = ""
        private set
    @Volatile var receivedFrames: Long = 0L
        private set
    @Volatile var statusText: String = "待机"
        private set

    private var client: Long = 0L
    private val audio = TouchpadAudio()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArrayList<() -> Unit>()

    fun addListener(cb: () -> Unit) {
        listeners.addIfAbsent(cb)
    }

    fun removeListener(cb: () -> Unit) {
        listeners.remove(cb)
    }

    fun isAnyActive(): Boolean = micActive || speakerActive

    fun toggleMute() {
        speakerMuted = !speakerMuted
        if (speakerMuted) audio.silence()
        notifyChanged()
    }

    private fun notifyChanged() {
        mainHandler.post { listeners.forEach { runCatching { it() } } }
    }

    @Synchronized
    private fun ensureClient(context: Context, host: SavedHost): Boolean {
        if (EntityControlManager.enabled) {
            statusText="请先关闭实体键鼠控制通道"
            notifyChanged()
            return false
        }
        if (client != 0L && targetAlias == host.alias) return true
        if (client != 0L) {
            runCatching { NativeBridge.disconnect(client) }
            client = 0L
        }
        val app = context.applicationContext
        val cfg = JSONObject()
            .put("identity_dir", HostStore.identityDir(app).absolutePath)
            .put("peer_certificate", host.certPath)
            .put("address", host.address)
            .put("alternatives", HostStore.alternatives(app, host.certPath))
            .put("codecs", JSONArray().put("h264"))
            .put("width", 1280)
            .put("height", 720)
            .put("receive_input_only", true)
            .put("auto_exit_secs", 0)
        val handle = runCatching { NativeBridge.connect(cfg.toString(), this) }.getOrDefault(0L)
        if (handle == 0L) {
            statusText = "媒体通道连接失败"
            notifyChanged()
            return false
        }
        client = handle
        targetAlias = host.alias
        return true
    }

    @Synchronized
    fun setMic(context: Context, host: SavedHost, enable: Boolean): Boolean {
        if (!enable) {
            audio.stop()
            micActive = false
            if (client != 0L) runCatching { NativeBridge.setAudio(client, false, speakerActive) }
            if (!isAnyActive()) stopAll(context)
            else updateForeground(context)
            notifyChanged()
            return true
        }
        if (!ensureClient(context, host)) return false
        runCatching { NativeBridge.setAudio(client, true, speakerActive) }
        micActive = true
        statusText = "正在向 ${host.alias} 发送 48kHz 双声道 PCM 音频"
        updateForeground(context)
        audio.start(client) { reason ->
            micActive = false
            statusText = reason
            notifyChanged()
        }
        notifyChanged()
        return true
    }

    @Synchronized
    fun setSpeaker(context: Context, host: SavedHost, enable: Boolean): Boolean {
        if (!enable) {
            speakerActive = false
            audio.silence()
            if (client != 0L) runCatching { NativeBridge.setAudio(client, micActive, false) }
            if (!isAnyActive()) stopAll(context)
            else updateForeground(context)
            notifyChanged()
            return true
        }
        if (!ensureClient(context, host)) return false
        speakerActive = true
        receivedFrames = 0L
        runCatching { NativeBridge.setAudio(client, micActive, true) }
        statusText = "正在接收 ${host.alias} 系统声音"
        updateForeground(context)
        notifyChanged()
        return true
    }

    private fun updateForeground(context: Context) {
        val parts = mutableListOf<String>()
        if (micActive) parts.add("麦克风发送中")
        if (speakerActive) parts.add("扬声器播放中")
        TunaKvmForegroundService.start(
            context.applicationContext,
            targetAlias.ifBlank { "局域网主机" },
            parts.joinToString(" · ").ifBlank { "媒体通道待机" },
            withMic = micActive
        )
    }

    @Synchronized
    fun stopAll(context: Context) {
        audio.stop()
        audio.silence()
        micActive = false
        speakerActive = false
        val handle = client
        client = 0L
        if (handle != 0L) runCatching { NativeBridge.disconnect(handle) }
        statusText = "待机"
        if (!EntityControlManager.enabled) {
            TunaKvmForegroundService.stop(context.applicationContext)
        }
        notifyChanged()
    }

    override fun onData(mime: String, bytes: ByteArray) {
        if (mime.startsWith("audio/pcm")) {
            if (!speakerActive || speakerMuted) return
            receivedFrames++
            audio.play(bytes)
            if (receivedFrames % 40L == 0L) notifyChanged()
        }
    }

    override fun onState(json: String) {
        val obj = runCatching { JSONObject(json) }.getOrNull() ?: return
        if (obj.optString("event") == "audio.epoch" || obj.optString("state") in listOf("disconnected","stopped")) audio.silence()
        if (obj.optString("state") in listOf("disconnected","stopped") && micActive) {
            audio.stop()
            micActive = false
            statusText = "连接中断，麦克风共享已关闭"
            notifyChanged()
        }
        if (obj.optString("state") == "connected" && client != 0L) {
            runCatching { NativeBridge.setAudio(client, micActive, speakerActive) }
            notifyChanged()
        }
    }

    override fun onVideoFrame(
        buffer: ByteBuffer,
        token: Long,
        mime: String,
        ptsUs: Long,
        flags: Int,
        session: Long
    ) {
        NativeBridge.releaseFrame(token)
    }
}
