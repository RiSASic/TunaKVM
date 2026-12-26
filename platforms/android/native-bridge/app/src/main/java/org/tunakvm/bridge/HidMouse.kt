package org.tunakvm.bridge

internal object HidMouse {
    // Report 1: three buttons, padding, signed relative X, Y and wheel.
    val descriptor = intArrayOf(
        0x05,1,0x09,2,0xa1,1,0x85,1,0x09,1,0xa1,0,
        0x05,9,0x19,1,0x29,3,0x15,0,0x25,1,0x95,3,0x75,1,0x81,2,
        0x95,1,0x75,5,0x81,3,0x05,1,0x09,0x30,0x09,0x31,0x09,0x38,
        0x15,0x81,0x25,0x7f,0x75,8,0x95,3,0x81,6,0xc0,0xc0
    ).map { it.toByte() }.toByteArray()
    fun report(button:Int,dx:Int,dy:Int,wheel:Int):ByteArray =
        byteArrayOf((button and 7).toByte(),dx.coerceIn(-127,127).toByte(),
            dy.coerceIn(-127,127).toByte(),wheel.coerceIn(-127,127).toByte())
}
