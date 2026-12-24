package org.tunakvm.bridge

/** Connection intent outlives a screen. Tickets invalidate late JNI callbacks. */
internal class OnlineState {
    @Volatile var ticket = 0L
        private set
    @Volatile var target = ""
        private set
    @Synchronized fun select(id: String): Long {
        if (target != id || id.isEmpty()) {
            ticket++
            target = id
        }
        return ticket
    }
    fun shouldReconnect(connected: Boolean) = target.isNotEmpty() && !connected
    fun accepts(t: Long) = ticket == t && target.isNotEmpty()
}

internal class CameraLifetime {
    private var version = 0L
    @Synchronized fun next() = ++version
    @Synchronized fun guard(id: Long, stale: () -> Unit, failed: () -> Unit, action: () -> Unit) {
        if (id != version) { runCatching(stale); return }
        try { action() } catch (_: Exception) {
            version++
            failed()
        }
    }
}
