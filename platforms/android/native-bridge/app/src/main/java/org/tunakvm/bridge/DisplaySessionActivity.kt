package org.tunakvm.bridge

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.res.Configuration
import android.graphics.Color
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

class DisplaySessionActivity : Activity(), SurfaceHolder.Callback, NativeBridge.Callback {
    private enum class InputMode { TOUCH, TRACKPAD, STYLUS }

    private lateinit var surface: DisplayInputSurface
    private lateinit var overlayBar: LinearLayout
    private lateinit var statusLabel: TextView
    private lateinit var modeBtn: Button
    private lateinit var audioBtn: Button

    private var client = 0L
    private var networkCallback: android.net.ConnectivityManager.NetworkCallback? = null
    private var decoder: MediaCodec? = null
    private var decoderMime: String? = null
    private var streamWidth = 1920
    private var streamHeight = 1080
    private var hostAddress = ""
    private var hostCert = ""
    private var hostAlias = ""
    private var inputMode = InputMode.TOUCH
    private var audioReceive = true

    @Volatile private var videoAllowed = true
    @Volatile private var videoSession = 0L
    private val codecLock = Any()
    private val audioLock = Any()
    private var audioTrack: AudioTrack? = null
    private var rendered = 0L
    private var dropped = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        hostAlias = intent.getStringExtra("host_alias").orEmpty().ifBlank { "远程主机" }
        hostAddress = intent.getStringExtra("host_address").orEmpty()
        hostCert = intent.getStringExtra("host_cert").orEmpty()

        val root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        surface = DisplayInputSurface()
        surface.holder.addCallback(this)
        root.addView(surface, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))

        overlayBar = buildOverlayBar()
        root.addView(overlayBar, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.WRAP_CONTENT,
            Gravity.TOP
        ))

        // 顶部悬浮唤醒按钮（当快捷条隐藏时，点击左上角/边缘即可展开）
        val toggleBtn = Button(this).apply {
            text = "☰"
            setTextColor(Color.WHITE)
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#88000000"))
                cornerRadius = 18f
            }
            setOnClickListener {
                overlayBar.visibility = if (overlayBar.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            }
        }
        root.addView(toggleBtn, FrameLayout.LayoutParams(108, 92, Gravity.TOP or Gravity.END).apply {
            topMargin = 16
            marginEnd = 16
        })

        setContentView(root)
    }

    private fun buildOverlayBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.parseColor("#CC111827"))
            setPadding(20, 14, 130, 14)
        }
        statusLabel = TextView(this).apply {
            text = "正在连接 $hostAlias…"
            setTextColor(Color.WHITE)
            textSize = 12f
        }
        modeBtn = makeBarBtn("模式: 直接触摸") {
            inputMode = when (inputMode) {
                InputMode.TOUCH -> InputMode.TRACKPAD
                InputMode.TRACKPAD -> InputMode.STYLUS
                InputMode.STYLUS -> InputMode.TOUCH
            }
            modeBtn.text = when (inputMode) {
                InputMode.TOUCH -> "模式: 直接触摸"
                InputMode.TRACKPAD -> "模式: 双指触控板"
                InputMode.STYLUS -> "模式: 手写笔"
            }
        }
        val kbBtn = makeBarBtn("软键盘") {
            surface.requestFocus()
            val imm = getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager
            imm.showSoftInput(surface, InputMethodManager.SHOW_IMPLICIT)
        }
        audioBtn = makeBarBtn("声音: 开") {
            audioReceive = !audioReceive
            audioBtn.text = if (audioReceive) "声音: 开" else "声音: 关"
            if (client != 0L) NativeBridge.setAudio(client, false, audioReceive)
        }
        val exitBtn = makeBarBtn("退出全屏") {
            reclaim()
            finish()
        }
        bar.addView(statusLabel, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        bar.addView(modeBtn)
        bar.addView(kbBtn)
        bar.addView(audioBtn)
        bar.addView(exitBtn)
        return bar
    }

    private fun makeBarBtn(label: String, onClick: () -> Unit): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            textSize = 11f
            setTextColor(Color.WHITE)
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#374151"))
                cornerRadius = 12f
            }
            setPadding(18, 8, 18, 8)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { marginStart = 10 }
            setOnClickListener { onClick() }
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        streamWidth = resources.displayMetrics.widthPixels.coerceIn(640, 3840)
        streamHeight = resources.displayMetrics.heightPixels.coerceIn(480, 2160)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        if (hostAddress.isEmpty() || hostCert.isEmpty()) return
        val w = resources.displayMetrics.widthPixels.coerceIn(640, 3840)
        val h = resources.displayMetrics.heightPixels.coerceIn(480, 2160)
        val cfg = JSONObject()
            .put("identity_dir", HostStore.identityDir(this).absolutePath)
            .put("peer_certificate", hostCert)
            .put("address", hostAddress)
            .put("codecs", JSONArray().put("hevc").put("h264"))
            .put("width", w)
            .put("height", h)
            .put("auto_exit_secs", 0)
        runCatching {
            client = NativeBridge.connect(cfg.toString(), this)
            NativeBridge.setAudio(client, false, audioReceive)
            networkCallback = NetworkDiscoveryHelper.registerNetworkCallback(this) {
                if (client != 0L) NativeBridge.reconnectNow(client)
            }
        }.onFailure { err ->
            statusLabel.text = "连接启动失败: ${err.message}"
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}
    override fun surfaceDestroyed(holder: SurfaceHolder) { reclaim() }

    private fun send(frame: JSONObject) {
        if (client != 0L) NativeBridge.sendInput(client, frame.toString())
    }

    private fun reclaim() {
        videoAllowed = false
        NetworkDiscoveryHelper.unregisterNetworkCallback(this, networkCallback)
        networkCallback = null
        if (client != 0L) {
            runCatching { send(JSONObject().put("type", "INPUT_RELEASE_ALL")) }
            NativeBridge.disconnect(client)
            client = 0L
        }
        synchronized(codecLock) {
            decoder?.let { runCatching { it.stop() }; it.release() }
            decoder = null
            decoderMime = null
        }
        synchronized(audioLock) {
            audioTrack?.let { runCatching { it.stop() }; it.release() }
            audioTrack = null
        }
        TunaKvmForegroundService.stop(this)
    }

    override fun onDestroy() {
        reclaim()
        super.onDestroy()
    }

    override fun onData(mime: String, bytes: ByteArray) {
        if (mime == "audio/pcm-s16le-48000-stereo" && audioReceive) {
            synchronized(audioLock) {
                val fmt = AudioFormat.Builder()
                    .setSampleRate(48000)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .build()
                val track = audioTrack ?: AudioTrack.Builder()
                    .setAudioFormat(fmt)
                    .setAudioAttributes(
                        AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                            .build()
                    )
                    .setBufferSizeInBytes(
                        AudioTrack.getMinBufferSize(
                            48000,
                            AudioFormat.CHANNEL_OUT_STEREO,
                            AudioFormat.ENCODING_PCM_16BIT
                        ).coerceAtLeast(3840)
                    )
                    .build()
                    .also { audioTrack = it; it.play() }
                runCatching { track.write(bytes, 0, bytes.size) }
            }
            return
        }
        if (mime == "text/plain") {
            Handler(Looper.getMainLooper()).post {
                (getSystemService(CLIPBOARD_SERVICE) as ClipboardManager)
                    .setPrimaryClip(ClipData.newPlainText("TunaKVM", bytes.toString(Charsets.UTF_8)))
            }
        }
    }

    override fun onState(json: String) {
        val state = runCatching { JSONObject(json) }.getOrNull() ?: return
        Handler(Looper.getMainLooper()).post {
            when (state.optString("state")) {
                "connecting" -> statusLabel.text = "正在连接 $hostAlias (${state.optString("address")})…"
                "connected" -> statusLabel.text = "已连接 $hostAlias（等待主机推流或直接交互）"
                "disconnected" -> {
                    val err = state.optString("error")
                    statusLabel.text = if (err.isNotBlank()) "断开重连中 · $err" else "连接中断，正在自动重连 $hostAlias…"
                }
                "stopped" -> statusLabel.text = "连接已停止"
            }
        }
        when (state.optString("event")) {
            "video.spec" -> {
                videoSession = state.optLong("session", 0)
                synchronized(codecLock) {
                    decoder?.let { runCatching { it.stop() }; it.release() }
                    decoder = null
                    decoderMime = null
                    state.optJSONObject("spec")?.let { spec ->
                        streamWidth = spec.optInt("width", 1920)
                        streamHeight = spec.optInt("height", 1080)
                    }
                }
                videoAllowed = true
                Handler(Looper.getMainLooper()).post {
                    statusLabel.text = "$hostAlias · ${streamWidth}×${streamHeight}"
                }
            }
            "video.stopped" -> {
                if (state.optLong("session", 0) == 0L || state.optLong("session", 0) == videoSession) {
                    videoAllowed = false
                    Handler(Looper.getMainLooper()).post {
                        synchronized(codecLock) {
                            decoder?.let { runCatching { it.stop() }; it.release() }
                            decoder = null
                            decoderMime = null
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
        for (info in ordered) {
            try {
                val codec = MediaCodec.createByCodecName(info.name)
                codec.configure(fmt, surface.holder.surface, null, 0)
                codec.start()
                Log.i("TunaKVM", "decoder started: ${info.name}")
                return codec
            } catch (e: Exception) {
                Log.w("TunaKVM", "decoder ${info.name} failed, trying fallback", e)
            }
        }
        return MediaCodec.createDecoderByType(mime).also {
            it.configure(fmt, surface.holder.surface, null, 0)
            it.start()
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
        try {
            synchronized(codecLock) {
                if (!videoAllowed || (session != 0L && session != videoSession) || !surface.holder.surface.isValid) return
                if (decoderMime != mime || decoder == null) {
                    decoder?.let { runCatching { it.stop() }; it.release() }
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
                val input = codec.getInputBuffer(index) ?: return
                val size = buffer.remaining()
                if (input.remaining() < size) return
                input.put(buffer)
                codec.queueInputBuffer(index, 0, size, ptsUs, flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG)
                drain(codec, 10_000)
            }
        } catch (e: Exception) {
            Log.e("TunaKVM", "decoder frame error", e)
            synchronized(codecLock) {
                decoder?.let { runCatching { it.stop() }; it.release() }
                decoder = null
                decoderMime = null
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
                if (videoAllowed) rendered++
            } else if (output != MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                return
            }
        }
    }

    inner class DisplayInputSurface : SurfaceView(this@DisplaySessionActivity) {
        private var lastX = 0f
        private var lastY = 0f

        init {
            isFocusable = true
            isFocusableInTouchMode = true
            requestFocus()
        }

        override fun onCheckIsTextEditor() = true

        override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
            outAttrs.inputType = android.text.InputType.TYPE_CLASS_TEXT
            return object : BaseInputConnection(this, false) {
                override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                    send(JSONObject().put("type", "INPUT_TEXT").put("commit_text", text?.toString() ?: "").put("composing_text", ""))
                    return true
                }
                override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
                    send(JSONObject().put("type", "INPUT_TEXT").put("commit_text", "").put("composing_text", text?.toString() ?: ""))
                    return true
                }
            }
        }

        override fun onGenericMotionEvent(event: MotionEvent): Boolean {
            return if (event.isFromSource(InputDevice.SOURCE_STYLUS)) onTouchEvent(event) else super.onGenericMotionEvent(event)
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            val idx = event.actionIndex
            val isPen = event.getToolType(idx) == MotionEvent.TOOL_TYPE_STYLUS ||
                event.getToolType(idx) == MotionEvent.TOOL_TYPE_ERASER
            if (isPen || inputMode == InputMode.STYLUS) {
                val tilt = event.getAxisValue(MotionEvent.AXIS_TILT).toDouble()
                val orient = event.getAxisValue(MotionEvent.AXIS_ORIENTATION).toDouble()
                send(
                    JSONObject()
                        .put("type", "INPUT_PEN")
                        .put("x", (event.getX(idx) / width.coerceAtLeast(1)).coerceIn(0f, 1f))
                        .put("y", (event.getY(idx) / height.coerceAtLeast(1)).coerceIn(0f, 1f))
                        .put("pressure", event.getPressure(idx).coerceIn(0f, 1f))
                        .put("tilt_x", Math.toDegrees(kotlin.math.atan(kotlin.math.tan(tilt) * kotlin.math.sin(orient))))
                        .put("tilt_y", Math.toDegrees(kotlin.math.atan(kotlin.math.tan(tilt) * kotlin.math.cos(orient))))
                        .put("hover", event.actionMasked == MotionEvent.ACTION_HOVER_MOVE)
                        .put("buttons", event.buttonState and 31)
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
                        val dx = (event.x - lastX).toDouble() * 1.6
                        val dy = (event.y - lastY).toDouble() * 1.6
                        lastX = event.x
                        lastY = event.y
                        if (event.pointerCount >= 2) {
                            send(JSONObject().put("type", "INPUT_POINTER").put("dx", 0.0).put("dy", 0.0).put("buttons", 0).put("wheel", JSONArray().put(0.0).put(dy * 2.0)))
                        } else {
                            send(JSONObject().put("type", "INPUT_POINTER").put("dx", dx).put("dy", dy).put("buttons", 0).put("wheel", JSONArray().put(0.0).put(0.0)))
                        }
                    }
                }
                return true
            }
            val contacts = JSONArray()
            for (i in 0 until event.pointerCount) {
                val phase = when {
                    event.actionMasked == MotionEvent.ACTION_CANCEL -> "cancel"
                    i == idx && event.actionMasked in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN) -> "down"
                    i == idx && event.actionMasked in listOf(MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP) -> "up"
                    else -> "move"
                }
                contacts.put(
                    JSONObject()
                        .put("pointer_id", event.getPointerId(i))
                        .put("phase", phase)
                        .put("x", (event.getX(i) / width.coerceAtLeast(1)).coerceIn(0f, 1f))
                        .put("y", (event.getY(i) / height.coerceAtLeast(1)).coerceIn(0f, 1f))
                )
            }
            send(JSONObject().put("type", "INPUT_TOUCH").put("contacts", contacts))
            return true
        }
    }
}
