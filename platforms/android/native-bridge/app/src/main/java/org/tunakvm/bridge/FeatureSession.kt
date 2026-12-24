package org.tunakvm.bridge

/** Interactive roles need a different hello. Hand ownership back on close. */
internal object FeatureSession {
    @Volatile private var owner = 0L
    fun busy() = owner != 0L
    @Synchronized fun connect(config:String, callback:NativeBridge.Callback):Long {
        if (busy() || MediaBridgeManager.isAnyActive()) return 0L
        owner = -1L
        try {
            EntityControlManager.suspendForFeature()
            owner = NativeBridge.connect(config,callback)
            return owner
        } finally {
            if (owner == -1L) owner=0L
            if (!busy()) EntityControlManager.resumeAfterFeature()
        }
    }
    @Synchronized fun disconnect(handle:Long) {
        if (handle == 0L || handle != owner) return
        try { NativeBridge.disconnect(handle) }
        finally { owner=0; EntityControlManager.resumeAfterFeature() }
    }
}
