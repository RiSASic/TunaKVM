package org.tunakvm.bridge

import android.media.*
import java.util.concurrent.atomic.AtomicBoolean

/** Microphone is opt-in, foreground-only and stops on pause or disconnect. */
internal class TouchpadAudio {
    private var player: AudioTrack? = null
    private var recording: AtomicBoolean? = null
    val sending get() = recording?.get() == true

    @Synchronized fun play(bytes: ByteArray) {
        val channel = AudioFormat.CHANNEL_OUT_STEREO
        val encoding = AudioFormat.ENCODING_PCM_16BIT
        val track = player ?: AudioTrack.Builder().setAudioFormat(
            AudioFormat.Builder().setEncoding(encoding).setSampleRate(48000).setChannelMask(channel).build()
        ).setBufferSizeInBytes(AudioTrack.getMinBufferSize(48000, channel, encoding).coerceAtLeast(7680))
            .build().also { player = it; it.play() }
        track.write(bytes, 0, bytes.size, AudioTrack.WRITE_NON_BLOCKING)
    }
    @Synchronized fun silence() {
        player?.release()
        player = null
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
