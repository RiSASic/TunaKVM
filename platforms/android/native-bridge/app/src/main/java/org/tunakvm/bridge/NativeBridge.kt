package org.tunakvm.bridge

import java.nio.ByteBuffer

object NativeBridge {
    init { System.loadLibrary("tunakvm_android_ffi") }
    @JvmStatic external fun createIdentity(directory: String): Boolean
    @JvmStatic external fun getIdentityFingerprint(directory: String): String
    @JvmStatic external fun validateInput(json: String): Boolean
    @JvmStatic external fun connect(config: String, callback: Callback): Long
    @JvmStatic external fun reconnectNow(client: Long): Boolean
    @JvmStatic external fun sendInput(client: Long, json: String): Boolean
    @JvmStatic external fun disconnect(client: Long)
    @JvmStatic external fun releaseFrame(frame: Long): Boolean
    @JvmStatic external fun discover(target: String, timeoutMs: Long): String
    @JvmStatic external fun discoverDetailed(requestJson: String): String
    @JvmStatic external fun pairWithKey(config: String): String
    @JvmStatic external fun requestInputFocus(client: Long, active: Boolean): Boolean
    @JvmStatic external fun inputReply(client: Long, session: Long, epoch: Long, seq: Long, fraction: Double): Boolean
    @JvmStatic external fun requestHostStream(client: Long, mode: String, width: Int, height: Int, fps: Int = 60, mbps: Int = 0): Boolean
    @JvmStatic external fun setAudio(client: Long, sendEnabled: Boolean, receiveEnabled: Boolean): Boolean
    @JvmStatic external fun sendCamera(client: Long, jpeg: ByteArray): Boolean
    @JvmStatic external fun sendAudioPcm(client: Long, pcm: ByteArray): Boolean
    @JvmStatic external fun sendFile(client: Long, name: String, fd: Int): Boolean
    @JvmStatic external fun sendClipboard(client: Long, mime: String, bytes: ByteArray): Boolean

    interface Callback {
        fun onData(mime: String, bytes: ByteArray)
        fun onState(json: String)
        // The direct buffer is valid until releaseFrame(token), which must be called once.
        fun onVideoFrame(buffer: ByteBuffer, token: Long, mime: String, ptsUs: Long, flags: Int, session: Long)
    }
}
