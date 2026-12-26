package org.tunakvm.bridge
import org.junit.Assert.*
import org.junit.Test
class LinkTest {
    private val link=WiredRoute("rndis0","192.168.42.1",24)
    @Test fun peerOnCable(){assertTrue(link.accepts("192.168.42.110"))}
    @Test fun invalidPeer(){
        for (ip in listOf("192.168.42.1","192.168.42.0","192.168.42.255","192.168.0.2","192.168.42.013","192.168.42.300","hostname"))
            assertFalse(ip,link.accepts(ip))
    }
    @Test fun pointToPoint(){assertTrue(WiredRoute("usb0","10.0.0.0",31).accepts("10.0.0.1"))}
    @Test fun mouseReport(){assertArrayEquals(byteArrayOf(1,-127,127,-1),HidMouse.report(9,-200,200,-1))}
    @Test fun released(){assertArrayEquals(ByteArray(4),HidMouse.report(0,0,0,0))}
}
