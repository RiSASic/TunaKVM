package org.tunakvm.bridge
import org.junit.Test
import org.junit.Assert.*

class LifetimeTest {
    @Test fun onlineReentryAndLateDisconnect() {
        val state=OnlineState()
        val old=state.select("desktop")
        assertEquals(old,state.select("desktop"))
        val other=state.select("other")
        assertFalse(state.accepts(old))
        assertTrue(state.accepts(other))
        state.select("")
        assertFalse(state.accepts(other))
        assertNotEquals(other,state.select("other"))
    }
    @Test fun networkRestoreHonorsOff() {
        val state=OnlineState()
        state.select("paired")
        assertFalse(state.shouldReconnect(true))
        assertTrue(state.shouldReconnect(false))
        state.select("")
        assertFalse(state.shouldReconnect(false))
    }
    @Test fun cameraDisconnectOnlyClosesFailedGeneration() {
        val camera=CameraLifetime()
        val online=OnlineState()
        val active=online.select("pc")
        val first=camera.next()
        var closed=0
        camera.guard(first,{fail()},{closed++}) { error("CAMERA_DISCONNECTED") }
        val next=camera.next()
        camera.guard(first,{}, {fail()}) { fail() }
        camera.guard(next,{fail()},{fail()}) { assertEquals(1,closed) }
        assertTrue(online.accepts(active))
    }
}
