package org.tunakvm.bridge

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class SavedHost(
    val fingerprint: String,
    val alias: String,
    val address: String,
    val certPath: String,
    val addresses: List<String> = listOf(address),
    val groupId: String = "",
    val groupName: String = "",
    val role: String = "member",
    val canInvite: Boolean = false
)

object HostStore {
    private const val PREF_NAME = "tunakvm_hosts_v2"
    private const val KEY_HOSTS = "hosts"
    private const val KEY_LAST_HOST = "last_host_fp"
    private const val KEY_GROUP_JSON = "active_group_v1"

    @Synchronized
    fun identityDir(context: Context): File {
        val dir = File(context.filesDir, "identity")
        if (!dir.exists()) dir.mkdirs()
        val cert = File(dir, "device.der")
        val key = File(dir, "private.der")
        if (!cert.isFile || !key.isFile) {
            NativeBridge.createIdentity(dir.absolutePath)
        }
        return dir
    }

    fun localFingerprint(context: Context): String {
        return runCatching {
            NativeBridge.getIdentityFingerprint(identityDir(context).absolutePath)
        }.getOrDefault("")
    }

    fun peersDir(context: Context): File {
        val dir = File(context.filesDir, "peers")
        if (!dir.exists()) dir.mkdirs()
        return dir
    }

    fun list(context: Context): List<SavedHost> {
        val raw = context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .getString(KEY_HOSTS, "[]") ?: "[]"
        val arr = runCatching { JSONArray(raw) }.getOrDefault(JSONArray())
        val out = mutableListOf<SavedHost>()
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val fp = o.optString("fingerprint")
            val addr = o.optString("address")
            val cert = o.optString("certPath")
            if (fp.isNotEmpty() && addr.isNotEmpty() && File(cert).isFile) {
                val addrsArr = o.optJSONArray("addresses")
                val addrs = mutableListOf<String>()
                if (addrsArr != null) {
                    for (j in 0 until addrsArr.length()) {
                        val a = addrsArr.optString(j)
                        if (a.isNotBlank()) addrs.add(a)
                    }
                }
                if (!addrs.contains(addr)) addrs.add(0, addr)
                out.add(
                    SavedHost(
                        fingerprint = fp,
                        alias = o.optString("alias").ifBlank { addr.substringBefore(':') },
                        address = addr,
                        certPath = cert,
                        addresses = addrs,
                        groupId = o.optString("groupId"),
                        groupName = o.optString("groupName"),
                        role = o.optString("role", "member"),
                        canInvite = o.optBoolean("canInvite", false)
                    )
                )
            }
        }
        return out
    }

    fun save(context: Context, host: SavedHost) {
        val existing = list(context).find { it.fingerprint == host.fingerprint }
        val mergedAddrs = (listOf(host.address) + host.addresses + (existing?.addresses ?: emptyList()))
            .filter { it.isNotBlank() }
            .distinct()
        val updated = host.copy(addresses = mergedAddrs)
        val current = list(context).filter { it.fingerprint != host.fingerprint }.toMutableList()
        current.add(0, updated)
        persist(context, current)
    }

    fun updateAddress(context: Context, fingerprint: String, newAddress: String) {
        val current = list(context)
        val target = current.find { it.fingerprint == fingerprint } ?: return
        val merged = (listOf(newAddress) + target.addresses).distinct()
        save(context, target.copy(address = newAddress, addresses = merged))
    }

    fun setLastConnected(context: Context, fingerprint: String) {
        context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(KEY_LAST_HOST, fingerprint)
            .apply()
    }

    fun getLastConnected(context: Context): SavedHost? {
        val fp = context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .getString(KEY_LAST_HOST, null) ?: return null
        return list(context).find { it.fingerprint == fp }
    }

    fun saveGroupJson(context: Context, json: String) {
        context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(KEY_GROUP_JSON, json)
            .apply()
    }

    fun loadGroupJson(context: Context): String? {
        return context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .getString(KEY_GROUP_JSON, null)
    }

    fun remove(context: Context, fingerprint: String) {
        val current = list(context)
        current.find { it.fingerprint == fingerprint }?.let {
            runCatching { File(it.certPath).delete() }
        }
        persist(context, current.filter { it.fingerprint != fingerprint })
    }

    private fun persist(context: Context, list: List<SavedHost>) {
        val arr = JSONArray()
        for (h in list) {
            val addrs = JSONArray()
            h.addresses.forEach { addrs.put(it) }
            arr.put(
                JSONObject()
                    .put("fingerprint", h.fingerprint)
                    .put("alias", h.alias)
                    .put("address", h.address)
                    .put("certPath", h.certPath)
                    .put("addresses", addrs)
                    .put("groupId", h.groupId)
                    .put("groupName", h.groupName)
                    .put("role", h.role)
                    .put("canInvite", h.canInvite)
            )
        }
        context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(KEY_HOSTS, arr.toString())
            .apply()
    }
}
