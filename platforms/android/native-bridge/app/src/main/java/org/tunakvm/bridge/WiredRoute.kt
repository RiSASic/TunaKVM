package org.tunakvm.bridge

import java.net.Inet4Address
import java.net.NetworkInterface

internal data class WiredRoute(val name:String,val ip:String,val prefix:Int) {
    fun accepts(target:String):Boolean {
        if (prefix !in 1..31) return false
        val local=ipv4(ip) ?: return false
        val remote=ipv4(target) ?: return false
        val mask= -1 shl (32-prefix)
        if (local==remote || (local and mask)!=(remote and mask)) return false
        return prefix==31 || (remote and mask.inv()) !in listOf(0,mask.inv())
    }
    companion object {
        private fun ipv4(value:String):Int? {
            val parts=value.split('.')
            if(parts.size!=4) return null
            var n=0
            for(part in parts) {
                val v=part.toIntOrNull() ?: return null
                if(v !in 0..255 || part!=v.toString()) return null
                n=(n shl 8) or v
            }
            return n
        }
        fun available():List<WiredRoute> = runCatching {
            NetworkInterface.getNetworkInterfaces().toList().filter { n ->
                n.isUp && n.name.lowercase().let { it.startsWith("rndis") || it.startsWith("usb") || it.startsWith("ncm") || it.startsWith("ecm") }
            }.flatMap { n -> n.interfaceAddresses.mapNotNull { addr ->
                val ip=(addr.address as? Inet4Address)?.hostAddress ?: return@mapNotNull null
                WiredRoute(n.name,ip,addr.networkPrefixLength.toInt())
            }}
        }.getOrDefault(emptyList())
    }
}
