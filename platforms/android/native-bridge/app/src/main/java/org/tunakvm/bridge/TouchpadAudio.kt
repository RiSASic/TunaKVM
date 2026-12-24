package org.tunakvm.bridge

import android.media.*
import java.util.concurrent.atomic.AtomicBoolean

/** Microphone is opt-in, foreground-only and stops on pause or disconnect. */
internal class TouchpadAudio {
    private val queue = java.util.concurrent.ArrayBlockingQueue<ByteArray>(24)
    @Volatile private var worker: Thread? = null
    private var drops = 0L
    private var recording: AtomicBoolean? = null
    val sending get() = recording?.get() == true

    // Single owner for AudioTrack. Neither JNI nor Activity callbacks perform blocking writes.
    @Synchronized fun play(bytes: ByteArray) {
        if (bytes.isEmpty() || bytes.size % 4 != 0) return
        if (!queue.offer(bytes)) {
            queue.poll()
            queue.offer(bytes)
            if (++drops % 200L == 1L) android.util.Log.w("TunaAudio", "queue overflow count=$drops")
        }
        if (worker == null) {
            val thread = Thread({ playback() }, "TunaKVM-playback")
            worker = thread
            thread.start()
        }
    }
    private fun playback() {
        val self = Thread.currentThread()
        var player: AudioTrack? = null
        fun release() {
            player?.let { track ->
                runCatching { track.pause(); track.flush() }
                runCatching { track.release() }
            }
            player = null
        }
        try {
            while (worker === self) {
                val data = synchronized(this) { if (worker === self) queue.poll() else null }
                if (data == null) {
                    Thread.sleep(3)
                    continue
                }
                try {
                    if (player == null) {
                        val channel = AudioFormat.CHANNEL_OUT_STEREO
                        val encoding = AudioFormat.ENCODING_PCM_16BIT
                        player = AudioTrack.Builder().setAudioFormat(
                            AudioFormat.Builder().setEncoding(encoding).setSampleRate(48000).setChannelMask(channel).build()
                        ).setBufferSizeInBytes(AudioTrack.getMinBufferSize(48000, channel, encoding).coerceAtLeast(7680)).build()
                        player!!.play()
                        android.util.Log.i("TunaAudio", "playback ready")
                    }
                    var offset = 0
                    var stalled = 0
                    while (worker === self && offset < data.size) {
                        val n = player!!.write(data, offset, data.size-offset, AudioTrack.WRITE_NON_BLOCKING)
                        check(n >= 0 && stalled < 50) { "AudioTrack write=$n" }
                        if (n == 0) { stalled++; Thread.sleep(2) }
                        else { offset += n; stalled = 0 }
                    }
                } catch (e: RuntimeException) {
                    android.util.Log.w("TunaAudio", "rebuilding output", e)
                    release()
                    Thread.sleep(250)
                }
            }
        } catch (_: InterruptedException) {
            // The next epoch owns a separate player.
        } finally { release() }
    }
    @Synchronized fun silence() {
        val thread = worker
        worker = null
        queue.clear()
        thread?.interrupt()
    }
    fun stop() {
        recording?.set(false)
        recording = null
    }
    @android.annotation.SuppressLint("MissingPermission")
    fun start(client: Long, onFailure: (String) -> Unit) {
        stop()
        val active = AtomicBoolean(true)
        recording = active
        Thread({
            runCatching {
                val channel = AudioFormat.CHANNEL_IN_MONO
                val encoding = AudioFormat.ENCODING_PCM_16BIT
                val size = AudioRecord.getMinBufferSize(48000, channel, encoding)
                check(size > 0) { "麦克风不支持 48 kHz" }
                val recorder = AudioRecord(MediaRecorder.AudioSource.MIC, 48000, channel, encoding, size.coerceAtLeast(3840))
                try {
                    if (!active.get()) return@runCatching
                    recorder.startRecording()
                    check(recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                    val mono = ByteArray(480)
                    while (active.get()) {
                        val n = recorder.read(mono, 0, mono.size)
                        check(n > 0 && n % 2 == 0) { "录音中断 ($n)" }
                        val stereo = ByteArray(n * 2)
                        for (i in 0 until n step 2) {
                            stereo[2*i] = mono[i]
                            stereo[2*i+1] = mono[i+1]
                            stereo[2*i+2] = mono[i]
                            stereo[2*i+3] = mono[i+1]
                        }
                        if (active.get()) NativeBridge.sendAudioPcm(client, stereo)
                    }
                } finally {
                    recorder.release()
                }
            }.onFailure {
                if (active.getAndSet(false)) onFailure(it.message ?: "录音失败")
            }
        }, "tuna-microphone").start()
    }
}
