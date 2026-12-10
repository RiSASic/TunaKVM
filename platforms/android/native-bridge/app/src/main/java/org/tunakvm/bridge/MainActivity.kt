package org.tunakvm.bridge

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.text.InputType
import android.util.Base64
import android.util.Log
import android.view.Gravity
import android.view.View
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

class MainActivity : Activity() {
    private lateinit var ipInput: EditText
    private lateinit var keyInput: EditText
    private lateinit var aliasInput: EditText
    private lateinit var pairBtn: Button
    private lateinit var scanBtn: Button
    private lateinit var statusBanner: TextView
    private lateinit var discoveredBox: LinearLayout
    private lateinit var savedHostsBox: LinearLayout
    private var preferredMode: String = "tablet"

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // 自动检测屏幕最小宽度：>= 600dp 默认推荐平板显示终端，否则推荐手机遥控终端
        preferredMode = if (resources.configuration.smallestScreenWidthDp >= 600) "tablet" else "phone"

        // 初始化纯净本机身份并校验 JNI 符号加载
        Thread {
            runCatching {
                HostStore.identityDir(this)
                Log.i("TunaKVM", "ANDROID_IDENTITY_AND_JNI_READY")
            }.onFailure {
                Log.e("TunaKVM", "JNI init failed", it)
            }
        }.start()

        setContentView(buildRootView())
        refreshSavedHosts()
    }

    override fun onResume() {
        super.onResume()
        refreshSavedHosts()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun roundedBg(fill: Int, stroke: Int = Color.TRANSPARENT, radiusDp: Int = 12): GradientDrawable {
        return GradientDrawable().apply {
            setColor(fill)
            cornerRadius = dp(radiusDp).toFloat()
            if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
        }
    }

    private fun buildRootView(): View {
        val scroll = ScrollView(this).apply {
            setBackgroundColor(Color.parseColor("#F5F7FA"))
            isFillViewport = true
        }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(20), dp(16), dp(28))
        }
        scroll.addView(root)

        // 顶部标题栏
        val header = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg(Color.parseColor("#2563EB"), radiusDp = 16)
            setPadding(dp(18), dp(18), dp(18), dp(18))
        }
        header.addView(TextView(this).apply {
            text = "TunaKVM 2.0"
            setTextColor(Color.WHITE)
            textSize = 22f
            typeface = Typeface.DEFAULT_BOLD
        })
        header.addView(TextView(this).apply {
            text = if (preferredMode == "tablet") {
                "当前设备适配：平板显示终端（无线扩展屏 / 全屏接管 / 手写笔）"
            } else {
                "当前设备适配：手机遥控终端（远程触控板 / 组合键 / 文本直传）"
            }
            setTextColor(Color.parseColor("#DBEAFE"))
            textSize = 12f
            setPadding(0, dp(4), 0, 0)
        })
        root.addView(header, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(14) })

        // 状态提示条
        statusBanner = TextView(this).apply {
            text = "就绪：点击「扫描局域网」或输入任意电脑 IP 与自定义连接密钥进行配对"
            textSize = 12f
            setTextColor(Color.parseColor("#1E40AF"))
            background = roundedBg(Color.parseColor("#EFF6FF"), Color.parseColor("#BFDBFE"), 10)
            setPadding(dp(12), dp(10), dp(12), dp(10))
        }
        root.addView(statusBanner, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(14) })

        // 局域网自动发现卡片
        val scanCard = makeCard("局域网自动发现")
        scanBtn = Button(this).apply {
            text = "扫描局域网 TunaKVM 主机"
            setTextColor(Color.WHITE)
            background = roundedBg(Color.parseColor("#2563EB"), radiusDp = 10)
            setOnClickListener { runDiscovery() }
        }
        scanCard.addView(scanBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            dp(42)
        ).apply { topMargin = dp(8) })
        discoveredBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(8), 0, 0)
        }
        scanCard.addView(discoveredBox)
        root.addView(scanCard, cardParams())

        // 配对连接卡片
        val pairCard = makeCard("添加常用主机（任意网段 IP + 自定义密钥）")
        ipInput = makeInput("对方电脑局域网 IP（例如 192.168.1.20）", InputType.TYPE_CLASS_TEXT)
        keyInput = makeInput("自定义连接密钥（需与对方电脑一致）", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD)
        aliasInput = makeInput("主机备注名（选填，例如 书房主力机）", InputType.TYPE_CLASS_TEXT)
        pairBtn = Button(this).apply {
            text = "配对并保存常用主机"
            setTextColor(Color.WHITE)
            background = roundedBg(Color.parseColor("#10B981"), radiusDp = 10)
            setOnClickListener { runPairing() }
        }
        pairCard.addView(ipInput, inputParams())
        pairCard.addView(keyInput, inputParams())
        pairCard.addView(aliasInput, inputParams())
        pairCard.addView(pairBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            dp(44)
        ).apply { topMargin = dp(10) })
        root.addView(pairCard, cardParams())

        // 已保存常用主机列表
        val hostsCard = makeCard("常用主机（点击进入显示终端或遥控触控板）")
        savedHostsBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(6), 0, 0)
        }
        hostsCard.addView(savedHostsBox)
        root.addView(hostsCard, cardParams())

        return scroll
    }

    private fun makeCard(title: String): LinearLayout {
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = roundedBg(Color.WHITE, Color.parseColor("#E5E7EB"), 14)
            setPadding(dp(14), dp(14), dp(14), dp(14))
            addView(TextView(this@MainActivity).apply {
                text = title
                setTextColor(Color.parseColor("#111827"))
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
            })
        }
    }

    private fun cardParams() = LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        LinearLayout.LayoutParams.WRAP_CONTENT
    ).apply { bottomMargin = dp(14) }

    private fun makeInput(hintText: String, type: Int): EditText {
        return EditText(this).apply {
            hint = hintText
            inputType = type
            textSize = 14f
            setTextColor(Color.parseColor("#111827"))
            setHintTextColor(Color.parseColor("#9CA3AF"))
            background = roundedBg(Color.parseColor("#F9FAFB"), Color.parseColor("#D1D5DB"), 8)
            setPadding(dp(12), dp(10), dp(12), dp(10))
        }
    }

    private fun inputParams() = LinearLayout.LayoutParams(
        LinearLayout.LayoutParams.MATCH_PARENT,
        LinearLayout.LayoutParams.WRAP_CONTENT
    ).apply { topMargin = dp(8) }

    private fun runDiscovery() {
        scanBtn.isEnabled = false
        scanBtn.text = "正在扫描局域网…"
        discoveredBox.removeAllViews()
        Thread {
            val raw = runCatching { NativeBridge.discover("255.255.255.255:24874", 1200) }
                .getOrElse { "[]" }
            val arr = runCatching { JSONArray(raw) }.getOrDefault(JSONArray())
            runOnUiThread {
                scanBtn.isEnabled = true
                scanBtn.text = "扫描局域网 TunaKVM 主机"
                discoveredBox.removeAllViews()
                if (arr.length() == 0) {
                    discoveredBox.addView(TextView(this).apply {
                        text = "未扫描到广播主机，可直接在下方手动输入对方 IP 连接"
                        textSize = 12f
                        setTextColor(Color.parseColor("#6B7280"))
                    })
                    return@runOnUiThread
                }
                for (i in 0 until arr.length()) {
                    val item = arr.optJSONObject(i) ?: continue
                    val addr = item.optString("address")
                    val ip = addr.substringBefore(':')
                    val platform = item.optJSONObject("capabilities")?.optString("platform").orEmpty()
                    val btn = Button(this).apply {
                        text = if (platform.isNotEmpty()) "$ip ($platform) · 点击填入" else "$ip · 点击填入"
                        isAllCaps = false
                        setTextColor(Color.parseColor("#1D4ED8"))
                        background = roundedBg(Color.parseColor("#EFF6FF"), Color.parseColor("#93C5FD"), 8)
                        setOnClickListener {
                            ipInput.setText(ip)
                            statusBanner.text = "已选择主机 IP: $ip，请输入双方一致的自定义连接密钥"
                        }
                    }
                    discoveredBox.addView(btn, LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        dp(38)
                    ).apply { topMargin = dp(6) })
                }
            }
        }.start()
    }

    private fun runPairing() {
        val rawIp = ipInput.text.toString().trim()
        val secret = keyInput.text.toString().trim()
        val alias = aliasInput.text.toString().trim()
        if (rawIp.isEmpty() || secret.isEmpty()) {
            statusBanner.text = "请先填写对方电脑局域网 IP 和自定义连接密钥"
            return
        }
        val pairAddr = if (rawIp.contains(':')) rawIp else "$rawIp:24873"
        val quicAddr = "${rawIp.substringBefore(':')}:24872"

        pairBtn.isEnabled = false
        pairBtn.text = "正在与 $rawIp 进行密钥配对…"
        statusBanner.text = "请在对方电脑输入相同密钥并点击连接，等待握手完成…"

        Thread {
            val result = runCatching {
                val idDir = HostStore.identityDir(this)
                val req = JSONObject()
                    .put("identity_dir", idDir.absolutePath)
                    .put("address", pairAddr)
                    .put("key", secret)
                val reply = JSONObject(NativeBridge.pairWithKey(req.toString()))
                val fp = reply.getString("fingerprint")
                val certB64 = reply.getString("certificate")
                val certBytes = Base64.decode(certB64, Base64.DEFAULT)
                val certFile = File(HostStore.peersDir(this), "$fp.der")
                certFile.writeBytes(certBytes)
                val host = SavedHost(
                    fingerprint = fp,
                    alias = alias.ifBlank { rawIp.substringBefore(':') },
                    address = quicAddr,
                    certPath = certFile.absolutePath
                )
                HostStore.save(this, host)
                host
            }
            runOnUiThread {
                pairBtn.isEnabled = true
                pairBtn.text = "配对并保存常用主机"
                result.onSuccess { host ->
                    ipInput.setText("")
                    keyInput.setText("")
                    aliasInput.setText("")
                    statusBanner.text = "配对成功！已保存「${host.alias}」(${host.address})"
                    refreshSavedHosts()
                }.onFailure { err ->
                    statusBanner.text = "配对未完成：${err.message ?: "请检查网络与密钥是否一致"}"
                }
            }
        }.start()
    }

    private fun refreshSavedHosts() {
        savedHostsBox.removeAllViews()
        val list = HostStore.list(this)
        if (list.isEmpty()) {
            savedHostsBox.addView(TextView(this).apply {
                text = "暂无已保存主机。完成一次配对后将永久保存在本机，随时一键直连。"
                textSize = 12f
                setTextColor(Color.parseColor("#6B7280"))
                setPadding(0, dp(6), 0, dp(6))
            })
            return
        }
        for (host in list) {
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                background = roundedBg(Color.parseColor("#F9FAFB"), Color.parseColor("#E5E7EB"), 10)
                setPadding(dp(12), dp(10), dp(12), dp(10))
            }
            row.addView(TextView(this).apply {
                text = "${host.alias}  (${host.address})"
                textSize = 14f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(Color.parseColor("#111827"))
            })
            val actions = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(8), 0, 0)
            }
            val displayBtn = Button(this).apply {
                text = "平板扩展屏/接管"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.WHITE)
                background = roundedBg(Color.parseColor("#2563EB"), radiusDp = 8)
                setOnClickListener { openDisplaySession(host) }
            }
            val remoteBtn = Button(this).apply {
                text = "手机遥控触控板"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.WHITE)
                background = roundedBg(Color.parseColor("#0EA5E9"), radiusDp = 8)
                setOnClickListener { openRemoteSession(host) }
            }
            val delBtn = Button(this).apply {
                text = "移除"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.parseColor("#EF4444"))
                background = roundedBg(Color.parseColor("#FEF2F2"), Color.parseColor("#FECACA"), 8)
                setOnClickListener {
                    HostStore.remove(this@MainActivity, host.fingerprint)
                    refreshSavedHosts()
                }
            }
            actions.addView(displayBtn, LinearLayout.LayoutParams(0, dp(36), 1f).apply { marginEnd = dp(6) })
            actions.addView(remoteBtn, LinearLayout.LayoutParams(0, dp(36), 1f).apply { marginEnd = dp(6) })
            actions.addView(delBtn, LinearLayout.LayoutParams(dp(58), dp(36)))
            row.addView(actions)
            savedHostsBox.addView(row, LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(8) })
        }
    }

    private fun openDisplaySession(host: SavedHost) {
        TunaKvmForegroundService.start(this, host.alias)
        startActivity(Intent(this, DisplaySessionActivity::class.java).apply {
            putExtra("host_alias", host.alias)
            putExtra("host_address", host.address)
            putExtra("host_cert", host.certPath)
        })
    }

    private fun openRemoteSession(host: SavedHost) {
        TunaKvmForegroundService.start(this, host.alias)
        startActivity(Intent(this, RemoteTouchpadActivity::class.java).apply {
            putExtra("host_alias", host.alias)
            putExtra("host_address", host.address)
            putExtra("host_cert", host.certPath)
        })
    }
}
