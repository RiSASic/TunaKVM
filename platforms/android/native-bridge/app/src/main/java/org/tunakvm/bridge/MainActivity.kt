package org.tunakvm.bridge

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.util.Log
import android.view.Gravity
import android.view.View
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

class MainActivity : Activity() {
    private lateinit var ipInput: EditText
    private lateinit var portInput: EditText
    private lateinit var keyInput: EditText
    private lateinit var aliasInput: EditText
    private lateinit var pairBtn: Button
    private lateinit var scanBtn: Button
    private lateinit var diagToggleBtn: Button
    private lateinit var diagText: TextView
    private lateinit var statusBanner: TextView
    private lateinit var identityLabel: TextView
    private lateinit var discoveredBox: LinearLayout
    private lateinit var savedHostsBox: LinearLayout
    private lateinit var groupCardBox: LinearLayout
    private lateinit var updateBannerBtn: Button
    private var preferredMode: String = "tablet"
    private var lastDiagSummary: String = ""
    private val updateHandler = Handler(Looper.getMainLooper())
    private val periodicUpdateTask = object : Runnable {
        override fun run() {
            checkGithubUpdate(manual = false)
            updateHandler.postDelayed(this, 6L * 60L * 60L * 1000L)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // 自动检测屏幕最小宽度：>= 600dp 默认推荐平板显示终端，否则推荐手机遥控终端
        preferredMode = if (resources.configuration.smallestScreenWidthDp >= 600) "tablet" else "phone"

        setContentView(buildRootView())

        // 幂等初始化本机身份并显示本机指纹
        Thread {
            runCatching {
                HostStore.identityDir(this)
                val fp = HostStore.localFingerprint(this)
                Log.i("TunaKVM", "ANDROID_IDENTITY_AND_JNI_READY fp=${fp.take(12)}")
                runOnUiThread {
                    if (fp.isNotEmpty()) {
                        identityLabel.text = "本机指纹：${fp.take(16)}…（独立设备证书）"
                    }
                }
            }.onFailure {
                Log.e("TunaKVM", "JNI init failed", it)
                runOnUiThread {
                    statusBanner.text = "原生组件初始化失败：${it.message}"
                }
            }
        }.start()

        refreshSavedHosts()
        refreshGroupPanel()
        updateHandler.postDelayed(periodicUpdateTask, 3000L)
    }

    override fun onDestroy() {
        updateHandler.removeCallbacks(periodicUpdateTask)
        super.onDestroy()
    }

    override fun onResume() {
        super.onResume()
        refreshSavedHosts()
        refreshGroupPanel()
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
            text = "TunaKVM"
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
        identityLabel = TextView(this).apply {
            text = "本机指纹：初始化中…"
            setTextColor(Color.parseColor("#BFDBFE"))
            textSize = 11f
            setPadding(0, dp(4), 0, 0)
        }
        header.addView(identityLabel)
        updateBannerBtn = Button(this).apply {
            text = "v0.0.2 · 检查 GitHub 更新"
            isAllCaps = false
            textSize = 11f
            setTextColor(Color.WHITE)
            background = roundedBg(Color.parseColor("#1D4ED8"), Color.parseColor("#60A5FA"), 8)
            setOnClickListener { checkGithubUpdate(manual = true) }
        }
        header.addView(updateBannerBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            dp(32)
        ).apply { topMargin = dp(8) })
        root.addView(header, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(14) })

        // 状态提示条
        statusBanner = TextView(this).apply {
            text = "就绪：点击「扫描局域网」或输入任意电脑 IP 与连接密钥进行 SPAKE2 配对"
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
        val scanCard = makeCard("局域网自动发现（多路径子网广播 + 已知地址缓存）")
        val scanRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        scanBtn = Button(this).apply {
            text = "扫描局域网 TunaKVM 主机"
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = roundedBg(Color.parseColor("#2563EB"), radiusDp = 10)
            setOnClickListener { runDiscovery() }
        }
        diagToggleBtn = Button(this).apply {
            text = "诊断"
            isAllCaps = false
            textSize = 12f
            setTextColor(Color.parseColor("#374151"))
            background = roundedBg(Color.parseColor("#F3F4F6"), Color.parseColor("#D1D5DB"), 10)
            setOnClickListener {
                diagText.visibility = if (diagText.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            }
        }
        scanRow.addView(scanBtn, LinearLayout.LayoutParams(0, dp(42), 1f).apply { marginEnd = dp(8) })
        scanRow.addView(diagToggleBtn, LinearLayout.LayoutParams(dp(64), dp(42)))
        scanCard.addView(scanRow, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { topMargin = dp(8) })

        discoveredBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(8), 0, 0)
        }
        scanCard.addView(discoveredBox)

        diagText = TextView(this).apply {
            visibility = View.GONE
            text = "点击「扫描局域网」后将显示各网卡发现诊断日志。"
            textSize = 11f
            typeface = Typeface.MONOSPACE
            setTextColor(Color.parseColor("#374151"))
            background = roundedBg(Color.parseColor("#F9FAFB"), Color.parseColor("#E5E7EB"), 8)
            setPadding(dp(10), dp(8), dp(10), dp(8))
        }
        scanCard.addView(diagText, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { topMargin = dp(8) })
        root.addView(scanCard, cardParams())

        // 配对连接卡片
        val pairCard = makeCard("添加常用主机（自动填充或手动 IP + 密钥配对）")
        val addrRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        ipInput = makeInput("对方电脑局域网 IP（如 10.50.10.101）", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI)
        portInput = makeInput("端口 24872", InputType.TYPE_CLASS_NUMBER).apply {
            setText("24872")
        }
        addrRow.addView(ipInput, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply { marginEnd = dp(6) })
        addrRow.addView(portInput, LinearLayout.LayoutParams(dp(96), LinearLayout.LayoutParams.WRAP_CONTENT))

        keyInput = makeInput("连接密钥（6位配对码或 8~128 位自定义密钥）", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD)
        aliasInput = makeInput("主机备注名（选填，例如 书房主力机）", InputType.TYPE_CLASS_TEXT)
        pairBtn = Button(this).apply {
            text = "SPAKE2 配对并固定证书"
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = roundedBg(Color.parseColor("#10B981"), radiusDp = 10)
            setOnClickListener { runPairing() }
        }
        pairCard.addView(addrRow, inputParams())
        pairCard.addView(keyInput, inputParams())
        pairCard.addView(aliasInput, inputParams())
        pairCard.addView(pairBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            dp(44)
        ).apply { topMargin = dp(10) })
        root.addView(pairCard, cardParams())

        // 设备组管理卡片
        val groupCard = makeCard("TunaKVM 设备组（加入一次，组内直连）")
        groupCardBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(6), 0, 0)
        }
        groupCard.addView(groupCardBox)
        root.addView(groupCard, cardParams())

        // 已保存常用主机列表
        val hostsCard = makeCard("已配对主机（独立证书固定 · 点击直连）")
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
        scanBtn.text = "正在多路径扫描局域网…"
        discoveredBox.removeAllViews()
        Thread {
            val saved = HostStore.list(this)
            val knownArr = JSONArray()
            saved.forEach { h -> h.addresses.forEach { knownArr.put(it) } }
            val ifacesArr = NetworkDiscoveryHelper.enumerateInterfacesJson()
            val req = JSONObject()
                .put("interfaces", ifacesArr)
                .put("known_addresses", knownArr)
                .put("timeout_ms", 1500)

            val result = runCatching {
                NetworkDiscoveryHelper.withMulticastLock(this) {
                    NativeBridge.discoverDetailed(req.toString())
                }
            }
            val report = result.getOrNull()?.let { runCatching { JSONObject(it) }.getOrNull() }
            val devices = report?.optJSONArray("devices") ?: JSONArray()
            val probes = report?.optJSONArray("probes") ?: JSONArray()

            // DHCP 地址缓存刷新：若发现的 node_id 匹配已保存可信设备，仅更新可达地址
            val savedByFp = saved.associateBy { it.fingerprint }
            var updatedKnown = 0
            for (i in 0 until devices.length()) {
                val item = devices.optJSONObject(i) ?: continue
                val fp = item.optString("node_id")
                val ip = item.optString("address")
                val port = item.optInt("port", 24872)
                if (fp in savedByFp && ip.isNotBlank()) {
                    HostStore.updateAddress(this, fp, "$ip:$port")
                    updatedKnown++
                }
            }

            val diagBuilder = StringBuilder()
            if (result.isFailure) {
                diagBuilder.append("发现调用异常: ${result.exceptionOrNull()?.message}\n")
            }
            diagBuilder.append("活动接口数: ${ifacesArr.length()} | 探测路径: ${probes.length()} | 发现设备: ${devices.length()}\n")
            for (i in 0 until probes.length()) {
                val p = probes.optJSONObject(i) ?: continue
                val err = p.optString("error")
                val ok = if (p.optBoolean("sent_ok")) "OK" else "FAIL"
                diagBuilder.append(
                    "[${p.optString("interface")}] ${p.optString("local_ip")} -> ${p.optString("target")} " +
                        "send=$ok resp=${p.optInt("responses")}" +
                        if (err.isNotBlank() && err != "null") " err=$err" else ""
                ).append('\n')
            }
            lastDiagSummary = diagBuilder.toString().trim()

            runOnUiThread {
                scanBtn.isEnabled = true
                scanBtn.text = "扫描局域网 TunaKVM 主机"
                diagText.text = lastDiagSummary
                discoveredBox.removeAllViews()
                if (updatedKnown > 0) {
                    refreshSavedHosts()
                }
                if (devices.length() == 0) {
                    discoveredBox.addView(TextView(this).apply {
                        text = "未扫描到同子网广播主机（跨子网请手动输入对方 IP；点击右侧「诊断」可查看网卡详情）"
                        textSize = 12f
                        setTextColor(Color.parseColor("#6B7280"))
                    })
                    return@runOnUiThread
                }
                for (i in 0 until devices.length()) {
                    val item = devices.optJSONObject(i) ?: continue
                    val ip = item.optString("address").substringBefore(':')
                    val port = item.optInt("port", 24872)
                    val hostname = item.optString("hostname")
                    val fp = item.optString("node_id")
                    val platform = item.optJSONObject("capabilities")?.optString("platform").orEmpty()
                    val isPaired = savedByFp.containsKey(fp)
                    val title = buildString {
                        if (hostname.isNotBlank()) append("$hostname · ")
                        append("$ip:$port")
                        if (platform.isNotBlank()) append(" ($platform)")
                        append(if (isPaired) " · 已配对" else " · 未认证提示")
                    }
                    val btn = Button(this).apply {
                        text = title
                        isAllCaps = false
                        setTextColor(Color.parseColor(if (isPaired) "#065F46" else "#1D4ED8"))
                        background = roundedBg(
                            Color.parseColor(if (isPaired) "#ECFDF5" else "#EFF6FF"),
                            Color.parseColor(if (isPaired) "#6EE7B7" else "#93C5FD"),
                            8
                        )
                        setOnClickListener {
                            ipInput.setText(ip)
                            portInput.setText(port.toString())
                            if (hostname.isNotBlank() && aliasInput.text.isBlank()) {
                                aliasInput.setText(hostname)
                            }
                            statusBanner.text = if (isPaired) {
                                "已定位已配对主机 $ip:$port，可直接从下方列表连接"
                            } else {
                                "已填入未认证主机提示 $ip:$port，请输入一致密钥完成 SPAKE2 配对"
                            }
                        }
                    }
                    discoveredBox.addView(btn, LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        dp(40)
                    ).apply { topMargin = dp(6) })
                }
            }
        }.start()
    }

    private fun runPairing() {
        val rawIp = ipInput.text.toString()
            .trim()
            .replace('。', '.')
            .replace('．', '.')
            .replace('：', ':')
            .replace(" ", "")
        val rawPort = portInput.text.toString().trim().toIntOrNull() ?: 24872
        val secret = keyInput.text.toString().trim()
        val alias = aliasInput.text.toString().trim()
        if (rawIp.isEmpty() || secret.isEmpty()) {
            statusBanner.text = "请先填写对方电脑局域网 IP 和连接密钥"
            return
        }
        val hostIp = rawIp.substringBefore(':')
        val pairAddr = if (rawIp.contains(':')) rawIp else "$hostIp:24873"
        val quicAddr = "$hostIp:$rawPort"

        pairBtn.isEnabled = false
        pairBtn.text = "正在与 $pairAddr 进行 SPAKE2 配对…"
        statusBanner.text = "请在对方电脑进入配对监听（端口 24873/UDP）并使用相同密钥，等待证书绑定…"

        Thread {
            val result = runCatching {
                val idDir = HostStore.identityDir(this)
                val peersDir = HostStore.peersDir(this)
                val req = JSONObject()
                    .put("identity_dir", idDir.absolutePath)
                    .put("peers_dir", peersDir.absolutePath)
                    .put("address", pairAddr)
                    .put("key", secret)
                val reply = JSONObject(NativeBridge.pairWithKey(req.toString()))
                val fp = reply.getString("fingerprint")
                val certPath = reply.optString("certificate_path").ifBlank { reply.getString("certificate") }
                val certFile = File(certPath)
                if (!certFile.isFile || certFile.length() == 0L) {
                    throw IllegalStateException("[tls_cert_failed] 对端证书文件未成功写入: $certPath")
                }
                val peerName = reply.optString("peer_name")
                val host = SavedHost(
                    fingerprint = fp,
                    alias = alias.ifBlank { peerName.ifBlank { hostIp } },
                    address = quicAddr,
                    certPath = certFile.absolutePath
                )
                HostStore.save(this, host)
                host
            }
            runOnUiThread {
                pairBtn.isEnabled = true
                pairBtn.text = "SPAKE2 配对并固定证书"
                result.onSuccess { host ->
                    ipInput.setText("")
                    keyInput.setText("")
                    aliasInput.setText("")
                    statusBanner.text = "配对成功并已固定证书！「${host.alias}」(${host.address}) 指纹 ${host.fingerprint.take(12)}…"
                    refreshSavedHosts()
                }.onFailure { err ->
                    statusBanner.text = "配对失败：${err.message ?: "请检查网络与密钥是否一致"}"
                }
            }
        }.start()
    }

    private fun refreshGroupPanel() {
        groupCardBox.removeAllViews()
        val raw = HostStore.loadGroupJson(this)
        val groupObj = raw?.let { runCatching { JSONObject(it) }.getOrNull() }
        if (groupObj == null) {
            groupCardBox.addView(TextView(this).apply {
                text = "当前未加入设备组。可创建新设备组，或在配对任意组成员后通过组同步自动获取其他成员直连信息。"
                textSize = 12f
                setTextColor(Color.parseColor("#6B7280"))
                setPadding(0, dp(4), 0, dp(8))
            })
            val nameInput = makeInput("设备组名称（例如 Home Studio）", InputType.TYPE_CLASS_TEXT)
            val createBtn = Button(this).apply {
                text = "创建本机为管理员的设备组"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.WHITE)
                background = roundedBg(Color.parseColor("#4F46E5"), radiusDp = 8)
                setOnClickListener {
                    val gName = nameInput.text.toString().trim().ifBlank { "My TunaKVM Group" }
                    val fp = HostStore.localFingerprint(this@MainActivity)
                    val gid = "grp-${System.currentTimeMillis().toString(16)}"
                    val obj = JSONObject()
                        .put("group_id", gid)
                        .put("group_name", gName)
                        .put("roster_version", 1)
                        .put("admin_device_id", fp)
                        .put("local_role", "admin")
                    HostStore.saveGroupJson(this@MainActivity, obj.toString())
                    statusBanner.text = "已创建设备组「$gName」($gid)，本机为组管理员"
                    refreshGroupPanel()
                }
            }
            groupCardBox.addView(nameInput, inputParams())
            groupCardBox.addView(createBtn, LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38)
            ).apply { topMargin = dp(8) })
            return
        }

        val gName = groupObj.optString("group_name", "TunaKVM Group")
        val gId = groupObj.optString("group_id", "")
        val role = groupObj.optString("local_role", "member")
        val ver = groupObj.optInt("roster_version", 1)
        groupCardBox.addView(TextView(this).apply {
            text = "$gName  ·  角色: $role  ·  目录版本 v$ver\nGroupID: $gId"
            textSize = 12f
            setTextColor(Color.parseColor("#1E3A8A"))
            background = roundedBg(Color.parseColor("#EEF2FF"), Color.parseColor("#C7D2FE"), 8)
            setPadding(dp(10), dp(8), dp(10), dp(8))
        })
        val leaveBtn = Button(this).apply {
            text = "退出当前设备组"
            isAllCaps = false
            textSize = 12f
            setTextColor(Color.parseColor("#DC2626"))
            background = roundedBg(Color.parseColor("#FEF2F2"), Color.parseColor("#FECACA"), 8)
            setOnClickListener {
                getSharedPreferences("tunakvm_hosts_v2", MODE_PRIVATE).edit().remove("active_group_v1").apply()
                statusBanner.text = "已退出设备组「$gName」"
                refreshGroupPanel()
            }
        }
        groupCardBox.addView(leaveBtn, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT,
            dp(34)
        ).apply { topMargin = dp(8) })
    }

    private fun refreshSavedHosts() {
        savedHostsBox.removeAllViews()
        val list = HostStore.list(this)
        if (list.isEmpty()) {
            savedHostsBox.addView(TextView(this).apply {
                text = "暂无已配对主机。完成一次 SPAKE2 配对后将固定对端证书，随时一键直连。"
                textSize = 12f
                setTextColor(Color.parseColor("#6B7280"))
                setPadding(0, dp(6), 0, dp(6))
            })
            return
        }
        val lastHost = HostStore.getLastConnected(this)
        if (lastHost != null) {
            val quickBtn = Button(this).apply {
                text = "快速重连上次主机：${lastHost.alias} (${lastHost.address})"
                isAllCaps = false
                textSize = 12f
                setTextColor(Color.WHITE)
                background = roundedBg(Color.parseColor("#059669"), radiusDp = 8)
                setOnClickListener {
                    if (preferredMode == "tablet") openDisplaySession(lastHost) else openRemoteSession(lastHost)
                }
            }
            savedHostsBox.addView(quickBtn, LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38)
            ).apply { bottomMargin = dp(8) })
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
            row.addView(TextView(this).apply {
                text = "指纹: ${host.fingerprint.take(16)}… · 已知地址: ${host.addresses.size} 个"
                textSize = 11f
                setTextColor(Color.parseColor("#6B7280"))
                setPadding(0, dp(2), 0, 0)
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
        HostStore.setLastConnected(this, host.fingerprint)
        TunaKvmForegroundService.start(this, host.alias)
        startActivity(Intent(this, DisplaySessionActivity::class.java).apply {
            putExtra("host_alias", host.alias)
            putExtra("host_address", host.address)
            putExtra("host_cert", host.certPath)
        })
    }

    private fun openRemoteSession(host: SavedHost) {
        HostStore.setLastConnected(this, host.fingerprint)
        TunaKvmForegroundService.start(this, host.alias)
        startActivity(Intent(this, RemoteTouchpadActivity::class.java).apply {
            putExtra("host_alias", host.alias)
            putExtra("host_address", host.address)
            putExtra("host_cert", host.certPath)
        })
    }

    private fun parseSemver(v: String): Triple<Int, Int, Int> {
        val clean = v.trim().removePrefix("v").removePrefix("V").substringBefore('-')
        val parts = clean.split('.')
        return Triple(
            parts.getOrNull(0)?.toIntOrNull() ?: 0,
            parts.getOrNull(1)?.toIntOrNull() ?: 0,
            parts.getOrNull(2)?.toIntOrNull() ?: 0
        )
    }

    private fun isNewer(latest: String, current: String): Boolean {
        val a = parseSemver(latest)
        val b = parseSemver(current)
        if (a.first != b.first) return a.first > b.first
        if (a.second != b.second) return a.second > b.second
        return a.third > b.third
    }

    private fun checkGithubUpdate(manual: Boolean) {
        val currentVersion = runCatching {
            packageManager.getPackageInfo(packageName, 0).versionName ?: "0.0.2"
        }.getOrDefault("0.0.2")
        if (manual) {
            updateBannerBtn.text = "正在从 GitHub 检查更新…"
        }
        Thread {
            val result = runCatching {
                val conn = (URL("https://api.github.com/repos/RiSASic/TunaKVM/releases/latest")
                    .openConnection() as HttpURLConnection).apply {
                    requestMethod = "GET"
                    connectTimeout = 8000
                    readTimeout = 8000
                    setRequestProperty("User-Agent", "TunaKVM-Android/$currentVersion")
                    setRequestProperty("Accept", "application/vnd.github+json")
                }
                val code = conn.responseCode
                if (code !in 200..299) error("HTTP $code")
                val body = conn.inputStream.bufferedReader().use { it.readText() }
                conn.disconnect()
                val obj = JSONObject(body)
                val tag = obj.optString("tag_name")
                val htmlUrl = obj.optString("html_url", "https://github.com/RiSASic/TunaKVM/releases")
                var downloadUrl = htmlUrl
                val assets = obj.optJSONArray("assets")
                if (assets != null) {
                    for (i in 0 until assets.length()) {
                        val a = assets.optJSONObject(i) ?: continue
                        val name = a.optString("name")
                        val url = a.optString("browser_download_url")
                        if (name.endsWith(".apk") && url.isNotEmpty()) {
                            downloadUrl = url
                            break
                        }
                    }
                }
                Triple(tag, isNewer(tag, currentVersion), downloadUrl)
            }
            runOnUiThread {
                result.onSuccess { (tag, hasUpdate, downloadUrl) ->
                    if (hasUpdate && tag.isNotBlank()) {
                        updateBannerBtn.text = "发现新版本 $tag · 点击下载更新"
                        updateBannerBtn.background = roundedBg(Color.parseColor("#059669"), Color.parseColor("#6EE7B7"), 8)
                        updateBannerBtn.setOnClickListener {
                            runCatching {
                                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(downloadUrl)))
                            }
                        }
                        if (manual) {
                            statusBanner.text = "检测到 GitHub 新版本 $tag（当前 v$currentVersion），点击顶部按钮即可下载"
                        }
                    } else {
                        updateBannerBtn.text = "v$currentVersion 已是最新 · 点击检查更新"
                        if (manual) {
                            statusBanner.text = "当前已是最新版本 v$currentVersion（GitHub 最新：$tag）"
                        }
                    }
                }.onFailure { err ->
                    updateBannerBtn.text = "v$currentVersion · 检查 GitHub 更新"
                    if (manual) {
                        statusBanner.text = "检查更新失败（离线或网络受限）：${err.message}"
                    }
                }
            }
        }.start()
    }
}
