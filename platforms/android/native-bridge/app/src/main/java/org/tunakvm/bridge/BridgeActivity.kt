package org.tunakvm.bridge
import android.app.Activity
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaFormat
import android.util.Log
import android.view.*
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer

class BridgeActivity : Activity(), SurfaceHolder.Callback, NativeBridge.Callback {
    private lateinit var surface: InputSurface
    private var client = 0L
    private var decoder: MediaCodec? = null
    private var decoderMime: String? = null
    private var config: JSONObject? = null
    @Volatile private var videoAllowed = true
    @Volatile private var videoSession = 0L
    private var rendered = 0L
    private var dropped = 0L
    private val codecLock = Any()
    private val audioLock = Any()
    private var audioTrack: android.media.AudioTrack? = null
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        surface = InputSurface(); surface.holder.addCallback(this); setContentView(surface)
        val lifetime = intent.getIntExtra("auto_exit_secs", 60).coerceIn(1, 3600)
        Handler(Looper.getMainLooper()).postDelayed({ reclaim(); finish() }, lifetime * 1000L)
        Thread {
            runCatching {
                Log.i("TunaKVM", "discovery=" + NativeBridge.discover("127.0.0.1:24874", 50))
                // Unknown handles must reach Rust validation instead of missing JNI symbols.
                for (test in listOf<() -> Unit>({ NativeBridge.requestInputFocus(0, false) }, { NativeBridge.setAudio(0, false, false) }, { NativeBridge.sendAudioPcm(0, ByteArray(4)) }, { NativeBridge.sendClipboard(0, "text/plain", byteArrayOf(65)) }, { NativeBridge.pairWithKey("{}") })) {
                    try { test() } catch (expected: IllegalStateException) { }
                }
                Log.i("TunaKVM", "JNI_CONTROL_EXPORTS_LOADED")
            }.onFailure { Log.e("TunaKVM", "JNI control load failure", it) }
        }.start()
        val codecs = MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos.filter { !it.isEncoder }
            .flatMap { info -> info.supportedTypes.filter { it == "video/hevc" || it == "video/avc" }.map { mime ->
                JSONObject().put("name", info.name).put("mime", mime).put("hardware", if (android.os.Build.VERSION.SDK_INT >= 29) info.isHardwareAccelerated else JSONObject.NULL)
            } }
        Log.i("TunaKVM", JSONObject().put("decoders", JSONArray(codecs)).toString())
        intent.getStringExtra("config_json")?.let { config = JSONObject(it).put("auto_exit_secs", lifetime) }
    }
    override fun surfaceCreated(holder: SurfaceHolder) {
        config?.let {
            val nativeConfig = JSONObject(it.toString()).apply { remove("decoder_name") }
            runCatching { client = FeatureSession.connect(nativeConfig.toString(), this) }
                .onFailure { error -> Log.e("TunaKVM", "native connect failed", error) }
        }
    }
    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) { }
    override fun surfaceDestroyed(holder: SurfaceHolder) { reclaim() }
    private fun send(frame: JSONObject) { if (client != 0L) NativeBridge.sendInput(client, frame.toString()) }
    private fun reclaim() {
        videoAllowed = false
        if (client != 0L) { runCatching { send(JSONObject().put("type", "INPUT_RELEASE_ALL")) }; FeatureSession.disconnect(client); client = 0L }
        synchronized(codecLock) { decoder?.let { runCatching { it.stop() }; it.release() }; decoder = null; decoderMime = null }
        synchronized(audioLock) { audioTrack?.let { runCatching { it.stop() }; it.release() }; audioTrack = null }
        Log.i("TunaKVM", JSONObject().put("event", "reclaimed").put("rendered", rendered).toString())
    }
    override fun onDestroy() { reclaim(); super.onDestroy() }
    override fun onData(mime: String, bytes: ByteArray) {
        if (mime == "audio/pcm-s16le-48000-stereo") {
            synchronized(audioLock) {
                val format = android.media.AudioFormat.Builder().setSampleRate(48000).setChannelMask(android.media.AudioFormat.CHANNEL_OUT_STEREO).setEncoding(android.media.AudioFormat.ENCODING_PCM_16BIT).build()
                val track = audioTrack ?: android.media.AudioTrack.Builder().setAudioFormat(format).setAudioAttributes(android.media.AudioAttributes.Builder().setUsage(android.media.AudioAttributes.USAGE_MEDIA).setContentType(android.media.AudioAttributes.CONTENT_TYPE_MUSIC).build()).setBufferSizeInBytes(android.media.AudioTrack.getMinBufferSize(48000, android.media.AudioFormat.CHANNEL_OUT_STEREO, android.media.AudioFormat.ENCODING_PCM_16BIT).coerceAtLeast(3840)).build().also { audioTrack = it; it.play() }
                runCatching { track.write(bytes, 0, bytes.size) }.onFailure { Log.w("TunaKVM", "audio playback failed", it) }
            }
            return
        }
        Log.i("TunaKVM", "native data mime=$mime bytes=${bytes.size}")
        if (mime == "text/plain") Handler(Looper.getMainLooper()).post {
            (getSystemService(CLIPBOARD_SERVICE) as android.content.ClipboardManager).setPrimaryClip(android.content.ClipData.newPlainText("TunaKVM", bytes.toString(Charsets.UTF_8)))
        }
    }
    override fun onState(json: String) {
        Log.i("TunaKVM", json)
        val state = JSONObject(json)
        if (state.optString("event") == "video.spec") {
            videoSession = state.optLong("session", 0)
            synchronized(codecLock) {
                decoder?.let { runCatching { it.stop() }; it.release() }; decoder = null; decoderMime = null
                state.optJSONObject("spec")?.let { spec -> config?.put("width", spec.optInt("width",1280))?.put("height",spec.optInt("height",720)) }
            }
            videoAllowed = true
        }
        if (state.optString("event") == "video.stopped" && (state.optLong("session",0) == 0L || state.optLong("session",0) == videoSession)) {
            videoAllowed = false
            Handler(Looper.getMainLooper()).post {
                synchronized(codecLock) { decoder?.let { runCatching { it.stop() }; it.release() }; decoder = null; decoderMime = null }
                runCatching { val canvas=surface.holder.lockCanvas(); if(canvas!=null) { canvas.drawColor(android.graphics.Color.BLACK);surface.holder.unlockCanvasAndPost(canvas) } }
            }
        }
        if (JSONObject(json).optString("event") == "input.granted") {
            Handler(Looper.getMainLooper()).post { intent.getStringExtra("test_input_json")?.let { frame -> if (client != 0L) NativeBridge.sendInput(client, frame) } }
        }
    }
    override fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long) {
        try {
            synchronized(codecLock) {
                if (!videoAllowed || (session != 0L && session != videoSession) || !surface.holder.surface.isValid) return
                if (decoderMime != mime) {
                    decoder?.stop(); decoder?.release()
                    val format = MediaFormat.createVideoFormat(mime, config?.optInt("width", 1280) ?: 1280, config?.optInt("height", 720) ?: 720)
                    format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                    decoder = (config?.optString("decoder_name")?.takeIf { it.isNotEmpty() }?.let { MediaCodec.createByCodecName(it) } ?: MediaCodec.createDecoderByType(mime)).also { it.configure(format, surface.holder.surface, null, 0); it.start() }
                    decoderMime = mime
                }
                val codec = decoder ?: return
                drain(codec, 0)
                var index = codec.dequeueInputBuffer(10_000)
                if (index < 0) { drain(codec, 10_000); index = codec.dequeueInputBuffer(10_000) }
                if (index < 0) { dropped++; Log.w("TunaKVM", "decoder backpressure dropped=$dropped rendered=$rendered"); return }
                val input = codec.getInputBuffer(index) ?: error("missing decoder buffer")
                check(input.remaining() >= buffer.remaining()) { "access unit exceeds codec buffer" }
                val size = buffer.remaining(); input.put(buffer)
                codec.queueInputBuffer(index, 0, size, ptsUs, flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG)
                drain(codec, 10_000)
                if (rendered > 0 && rendered % 30L == 0L) Log.i("TunaKVM", "rendered=$rendered dropped=$dropped decoder=${codec.name}")
            }
        } catch (error: Exception) {
            Log.e("TunaKVM", "decoder failure", error)
            synchronized(codecLock) { decoder?.let { runCatching { it.stop() }; it.release() }; decoder = null; decoderMime = null }
        } finally { NativeBridge.releaseFrame(token) }
    }
    private fun drain(codec: MediaCodec, waitUs: Long) {
        val info = MediaCodec.BufferInfo()
        var wait = waitUs
        repeat(16) {
            val output = codec.dequeueOutputBuffer(info, wait)
            wait = 0
            if (output >= 0) { codec.releaseOutputBuffer(output, videoAllowed); if (videoAllowed) rendered++ }
            else if (output == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) Log.i("TunaKVM", "format=" + codec.outputFormat)
            else return
        }
    }
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode == KeyEvent.KEYCODE_F12 && event.isCtrlPressed && event.isAltPressed) { reclaim(); finish(); return true }
        val usage = when (event.keyCode) {
            in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> 4 + event.keyCode - KeyEvent.KEYCODE_A
            in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9 -> 30 + event.keyCode - KeyEvent.KEYCODE_1
            KeyEvent.KEYCODE_0 -> 39; KeyEvent.KEYCODE_ENTER -> 40; KeyEvent.KEYCODE_ESCAPE -> 41
            KeyEvent.KEYCODE_DEL -> 42; KeyEvent.KEYCODE_TAB -> 43; KeyEvent.KEYCODE_SPACE -> 44
            KeyEvent.KEYCODE_CTRL_LEFT -> 224; KeyEvent.KEYCODE_SHIFT_LEFT -> 225; KeyEvent.KEYCODE_ALT_LEFT -> 226; KeyEvent.KEYCODE_META_LEFT -> 227
            KeyEvent.KEYCODE_CTRL_RIGHT -> 228; KeyEvent.KEYCODE_SHIFT_RIGHT -> 229; KeyEvent.KEYCODE_ALT_RIGHT -> 230; KeyEvent.KEYCODE_META_RIGHT -> 231
            else -> return super.dispatchKeyEvent(event)
        }
        send(JSONObject().put("type", "INPUT_KEY").put("usage", usage).put("down", event.action == KeyEvent.ACTION_DOWN).put("modifiers", 0).put("mapping", "smart"))
        return true
    }
    inner class InputSurface : SurfaceView(this@BridgeActivity) {
        init { isFocusable = true; isFocusableInTouchMode = true; requestFocus() }
        override fun onCheckIsTextEditor() = true
        override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
            outAttrs.inputType = android.text.InputType.TYPE_CLASS_TEXT
            return object : BaseInputConnection(this, false) {
                override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean { sendText(text?.toString() ?: "", ""); return true }
                override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean { sendText("", text?.toString() ?: ""); return true }
                override fun finishComposingText(): Boolean { sendText("", ""); return true }
                private fun sendText(commit: String, composing: String) { send(JSONObject().put("type", "INPUT_TEXT").put("commit_text", commit).put("composing_text", composing)) }
            }
        }
        override fun onGenericMotionEvent(event: MotionEvent): Boolean {
            return if (event.isFromSource(InputDevice.SOURCE_STYLUS)) onTouchEvent(event) else super.onGenericMotionEvent(event)
        }
        override fun onTouchEvent(event: MotionEvent): Boolean {
            val index = event.actionIndex
            if (event.getToolType(index) == MotionEvent.TOOL_TYPE_STYLUS || event.getToolType(index) == MotionEvent.TOOL_TYPE_ERASER) {
                send(JSONObject().put("type", "INPUT_PEN").put("x", (event.getX(index)/width.coerceAtLeast(1)).coerceIn(0f,1f)).put("y", (event.getY(index)/height.coerceAtLeast(1)).coerceIn(0f,1f))
                    .put("pressure", event.getPressure(index).coerceIn(0f,1f)).put("tilt_x", Math.toDegrees(kotlin.math.atan(kotlin.math.tan(event.getAxisValue(MotionEvent.AXIS_TILT).toDouble()) * kotlin.math.sin(event.getAxisValue(MotionEvent.AXIS_ORIENTATION).toDouble())))).put("tilt_y", Math.toDegrees(kotlin.math.atan(kotlin.math.tan(event.getAxisValue(MotionEvent.AXIS_TILT).toDouble()) * kotlin.math.cos(event.getAxisValue(MotionEvent.AXIS_ORIENTATION).toDouble())))).put("hover", event.actionMasked == MotionEvent.ACTION_HOVER_MOVE)
                    .put("buttons", event.buttonState and 31).put("eraser", event.getToolType(index) == MotionEvent.TOOL_TYPE_ERASER).put("palm_rejection", true))
            } else {
                val contacts = JSONArray()
                for (i in 0 until event.pointerCount) {
                    val phase = when {
                        event.actionMasked == MotionEvent.ACTION_CANCEL -> "cancel"
                        i == index && event.actionMasked in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN) -> "down"
                        i == index && event.actionMasked in listOf(MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP) -> "up"
                        else -> "move"
                    }
                    contacts.put(JSONObject().put("pointer_id", event.getPointerId(i)).put("phase", phase).put("x", (event.getX(i)/width.coerceAtLeast(1)).coerceIn(0f,1f)).put("y", (event.getY(i)/height.coerceAtLeast(1)).coerceIn(0f,1f)))
                }
                send(JSONObject().put("type", "INPUT_TOUCH").put("contacts", contacts))
            }
            return true
        }
    }
}
