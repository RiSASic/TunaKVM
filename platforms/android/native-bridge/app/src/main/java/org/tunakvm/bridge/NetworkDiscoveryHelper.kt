package org.tunakvm.bridge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.net.Inet4Address
import java.net.NetworkInterface

object NetworkDiscoveryHelper {
    private val excludedPrefixes = listOf(
        "lo", "rmnet", "ccmni", "p2p", "tun", "tap", "wg", "zt", "tailscale", "docker", "br-", "dummy", "veth"
    )

    fun enumerateInterfacesJson(): JSONArray {
        val arr = JSONArray()
        val seen = mutableSetOf<String>()
        runCatching {
            val ifaces = NetworkInterface.getNetworkInterfaces() ?: return arr
            while (ifaces.hasMoreElements()) {
                val nif = ifaces.nextElement()
                val name = nif.name.orEmpty().lowercase()
                if (!nif.isUp || nif.isLoopback || excludedPrefixes.any { name.startsWith(it) }) continue
                for (ia in nif.interfaceAddresses) {
                    val addr = ia.address as? Inet4Address ?: continue
                    val localIp = addr.hostAddress ?: continue
                    if (addr.isLoopbackAddress || addr.isLinkLocalAddress) continue
                    val brd = (ia.broadcast as? Inet4Address)?.hostAddress
                        ?: computeBroadcast(addr.address, ia.networkPrefixLength)
                        ?: continue
                    val key = "$localIp->$brd"
                    if (seen.add(key)) {
                        arr.put(
                            JSONObject()
                                .put("name", nif.name)
                                .put("local_ip", localIp)
                                .put("broadcast", brd)
                        )
                    }
                }
            }
        }.onFailure {
            Log.w("TunaKVM", "enumerateInterfaces failed", it)
        }
        return arr
    }

    private fun computeBroadcast(ipBytes: ByteArray, prefixLen: Short): String? {
        if (ipBytes.size != 4 || prefixLen <= 0 || prefixLen >= 32) return null
        val ip = ((ipBytes[0].toInt() and 0xFF) shl 24) or
            ((ipBytes[1].toInt() and 0xFF) shl 16) or
            ((ipBytes[2].toInt() and 0xFF) shl 8) or
            (ipBytes[3].toInt() and 0xFF)
        val mask = (-1 shl (32 - prefixLen.toInt()))
        val brd = (ip and mask) or mask.inv()
        return "${(brd ushr 24) and 0xFF}.${(brd ushr 16) and 0xFF}.${(brd ushr 8) and 0xFF}.${brd and 0xFF}"
    }

    fun <T> withMulticastLock(context: Context, block: () -> T): T {
        val wifi = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val lock = runCatching {
            wifi?.createMulticastLock("TunaKVM-Discovery")?.apply {
                setReferenceCounted(false)
                acquire()
            }
        }.getOrNull()
        return try {
            block()
        } finally {
            runCatching {
                if (lock != null && lock.isHeld) lock.release()
            }
        }
    }

    fun registerNetworkCallback(context: Context, onNetworkChanged: () -> Unit): ConnectivityManager.NetworkCallback? {
        val cm = context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return null
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                onNetworkChanged()
            }
        }
        return runCatching {
            val req = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build()
            cm.registerNetworkCallback(req, cb)
            cb
        }.getOrNull()
    }

    fun unregisterNetworkCallback(context: Context, cb: ConnectivityManager.NetworkCallback?) {
        if (cb == null) return
        val cm = context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return
        runCatching { cm.unregisterNetworkCallback(cb) }
    }
}
