package org.tunakvm.bridge

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class SavedHost(
    val fingerprint: String,
    val alias: String,
    val address: String,
    val certPath: String
)

object HostStore {
    private const val PREF_NAME = "tunakvm_hosts_v2"
    private const val KEY_HOSTS = "hosts"

    fun identityDir(context: Context): File {
        val dir = File(context.filesDir, "identity")
        if (!dir.exists()) dir.mkdirs()
        NativeBridge.createIdentity(dir.absolutePath)
        return dir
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
                out.add(
                    SavedHost(
                        fingerprint = fp,
                        alias = o.optString("alias").ifBlank { addr.substringBefore(':') },
                        address = addr,
                        certPath = cert
                    )
                )
            }
        }
        return out
    }

    fun save(context: Context, host: SavedHost) {
        val current = list(context).filter { it.fingerprint != host.fingerprint }.toMutableList()
        current.add(0, host)
        persist(context, current)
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
            arr.put(
                JSONObject()
                    .put("fingerprint", h.fingerprint)
                    .put("alias", h.alias)
                    .put("address", h.address)
                    .put("certPath", h.certPath)
            )
        }
        context.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(KEY_HOSTS, arr.toString())
            .apply()
    }
}
