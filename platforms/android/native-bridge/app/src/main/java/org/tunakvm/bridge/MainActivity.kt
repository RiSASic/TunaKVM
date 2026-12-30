package org.tunakvm.bridge

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.NotificationManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

class MainActivity : Activity() {
    private var activeTab = Section.HOME
    private var selectedHostFp: String = ""
    private var statusMessage: String = "就绪"
    private lateinit var contentContainer: FrameLayout
    private lateinit var navButtons: MutableMap<Section, Button>

    private var isDark = false
    private val bgMain get() = if (isDark) Color.parseColor("#111318") else Color.parseColor("#F5F6F8")
    private val bgNav get() = if (isDark) Color.parseColor("#161920") else Color.parseColor("#FFFFFF")
    private val bgCard get() = if (isDark) Color.parseColor("#1C2029") else Color.parseColor("#FFFFFF")
    private val bgSub get() = if (isDark) Color.parseColor("#232834") else Color.parseColor("#F1F3F6")
    private val borderCol get() = if (isDark) Color.parseColor("#2A303D") else Color.parseColor("#E2E6EC")
    private val textPrimary get() = if (isDark) Color.parseColor("#F3F4F6") else Color.parseColor("#111827")
    private val textMuted get() = if (isDark) Color.parseColor("#9CA3AF") else Color.parseColor("#6B7280")
    private val accentBlue = Color.parseColor("#2563EB")
    private val statusGreen = Color.parseColor("#10B981")
    private val statusAmber = Color.parseColor("#D97706")
    private val statusRed = Color.parseColor("#EF4444")

    private val stateListener: () -> Unit = { renderActiveTab() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        isDark = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    }

    private var inWorkspace = false
    private val permissionWatch = object : Runnable {
        override fun run() {
            if (inWorkspace != TunaKvmAccessibilityService.isRunning()) updateAccess()
            window.decorView.postDelayed(this, 500)
        }
    }

    private fun updateAccess() {
        if (!TunaKvmAccessibilityService.isRunning()) {
            inWorkspace = false
            detachWorkspace()
            if (EntityControlManager.enabled) EntityControlManager.stop(this, false)
            if (MediaBridgeManager.isAnyActive()) MediaBridgeManager.stopAll(this)
            val page = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(24), dp(32), dp(24), dp(24))
                addView(sectionTitle("TunaKVM · 完成键鼠授权", "服务连接后自动进入工作区。撤销权限将暂停共享。"))
                addView(card {
                    addView(sectionTitle("无障碍服务 · 未连接",
                        "允许已配对电脑在受控模式下模拟点击、滑动、按键和返回。请在系统无障碍设置中找到 TunaKVM 并启用。"))
                    addView(primaryBtn("打开无障碍设置") {
                        runCatching { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
                            .onFailure { Toast.makeText(this@MainActivity, "请手动打开系统无障碍设置", Toast.LENGTH_LONG).show() }
                    })
                    addView(secondaryBtn("重新检测") { updateAccess() })
                })
                // Sending pen events to a paired host never requires local input injection.
                addView(secondaryBtn("仅使用数位板（无需无障碍）") {
                    val hosts = HostStore.list(this@MainActivity)
                    if (hosts.isEmpty()) {
                        showPairDialog()
                    } else {
                        AlertDialog.Builder(this@MainActivity)
                            .setTitle("选择接收笔输入的电脑")
                            .setItems(hosts.map { it.alias + " · " + it.fingerprint.take(8) }.toTypedArray()) { _, index ->
                                launchWorkspace(hosts[index], "pad")
                            }
                            .setNegativeButton("取消", null)
                            .show()
                    }
                })
                addView(secondaryBtn("仅使用蓝牙触控板（无需无障碍）") { openBluetooth() })
                addView(secondaryBtn("退出") { finishAndRemoveTask() })
            }
            setContentView(ScrollView(this).apply { setBackgroundColor(bgMain); addView(page) })
            return
        }
        if (!inWorkspace) {
            HostStore.identityDir(this)
            val saved = HostStore.list(this)
            selectedHostFp = HostStore.getLastConnected(this)?.fingerprint.orEmpty().ifBlank { saved.firstOrNull()?.fingerprint.orEmpty() }
            navButtons = mutableMapOf()
            setContentView(buildShell())
            inWorkspace = true
        }
        EntityControlManager.foreground(true)
        EntityControlManager.restore(this)
        EntityControlManager.addListener(stateListener)
        MediaBridgeManager.addListener(stateListener)
        renderActiveTab()
    }

    override fun onResume() {
        super.onResume()
        updateAccess()
        window.decorView.postDelayed(permissionWatch, 500)
    }

    private fun detachWorkspace() {
        EntityControlManager.removeListener(stateListener)
        EntityControlManager.foreground(false)
        MediaBridgeManager.removeListener(stateListener)
    }

    override fun onPause() {
        window.decorView.removeCallbacks(permissionWatch)
        detachWorkspace()
        super.onPause()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        isDark = (newConfig.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        detachWorkspace()
        inWorkspace = false
        if (hasWindowFocus()) updateAccess()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun boxDrawable(fill: Int, stroke: Int = Color.TRANSPARENT, r: Int = 12): GradientDrawable =
        GradientDrawable().apply {
            setColor(fill)
            cornerRadius = dp(r).toFloat()
            if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
        }

    private fun currentHost(): SavedHost? {
        val all = HostStore.list(this)
        if (all.isEmpty()) return null
        return all.firstOrNull { it.fingerprint == selectedHostFp } ?: all.first().also {
            selectedHostFp = it.fingerprint
        }
    }

    private fun buildShell(): View {
        val widthDp = resources.configuration.screenWidthDp
        val wideLayout = BuildConfig.HD && widthDp >= 600

        return if (wideLayout) {
            LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setBackgroundColor(bgMain)

                val rail = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.VERTICAL
                    setBackgroundColor(bgNav)
                    setPadding(dp(14), dp(20), dp(14), dp(16))
                }
                rail.addView(TextView(this@MainActivity).apply {
                    text = if (BuildConfig.HD) "TunaKVM HD" else "TunaKVM"
                    textSize = 18f
                    typeface = Typeface.DEFAULT_BOLD
                    setTextColor(textPrimary)
                    setPadding(dp(8), 0, 0, dp(2))
                })
                val appVerName = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "0.0.3-rescue"
                rail.addView(TextView(this@MainActivity).apply {
                    text = "v$appVerName"
                    textSize = 11f
                    setTextColor(textMuted)
                    setPadding(dp(8), 0, 0, dp(18))
                })
                Section.entries.forEach { tab ->
                    val btn = makeNavBtn(tab, true)
                    navButtons[tab] = btn
                    rail.addView(btn, LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT
                    ).apply { bottomMargin = dp(6) })
                }

                addView(ScrollView(this@MainActivity).apply { addView(rail) }, LinearLayout.LayoutParams(dp(184), LinearLayout.LayoutParams.MATCH_PARENT))
                addView(View(this@MainActivity).apply { setBackgroundColor(borderCol) }, LinearLayout.LayoutParams(dp(1), LinearLayout.LayoutParams.MATCH_PARENT))

                contentContainer = FrameLayout(this@MainActivity).apply { setBackgroundColor(bgMain) }
                addView(contentContainer, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f))
            }
        } else {
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setBackgroundColor(bgMain)

                val header = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setBackgroundColor(bgNav)
                    setPadding(dp(16), dp(14), dp(16), dp(12))
                }
                header.addView(TextView(this@MainActivity).apply {
                    text = if (BuildConfig.HD) "TunaKVM HD" else "TunaKVM"
                    textSize = 17f
                    typeface = Typeface.DEFAULT_BOLD
                    setTextColor(textPrimary)
                }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                val phoneVer = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "0.0.3"
                header.addView(TextView(this@MainActivity).apply {
                    text = "v$phoneVer"
                    textSize = 11f
                    setTextColor(textMuted)
                })
                addView(header)
                addView(View(this@MainActivity).apply { setBackgroundColor(borderCol) }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)))

                contentContainer = FrameLayout(this@MainActivity).apply { setBackgroundColor(bgMain) }
                addView(contentContainer, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))

                addView(View(this@MainActivity).apply { setBackgroundColor(borderCol) }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)))
                val bottomBar = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    setBackgroundColor(bgNav)
                    setPadding(dp(6), dp(6), dp(6), dp(8))
                }
                Section.entries.forEach { tab ->
                    val btn = makeNavBtn(tab, false)
                    navButtons[tab] = btn
                    bottomBar.addView(btn, LinearLayout.LayoutParams(dp(96), LinearLayout.LayoutParams.WRAP_CONTENT))
                }
                addView(HorizontalScrollView(this@MainActivity).apply { addView(bottomBar) })
            }
        }
    }

    private fun makeNavBtn(tab: Section, isRail: Boolean): Button = Button(this).apply {
        text = tab.title
        if (isRail) {
            setCompoundDrawablesRelativeWithIntrinsicBounds(tab.icon, 0, 0, 0)
            compoundDrawablePadding = dp(10)
        }
        isAllCaps = false
        textSize = if (isRail) 13f else 11f
        gravity = if (isRail) (Gravity.START or Gravity.CENTER_VERTICAL) else Gravity.CENTER
        setPadding(dp(if (isRail) 14 else 4), dp(10), dp(if (isRail) 14 else 4), dp(10))
        setOnClickListener {
            activeTab = tab
            renderActiveTab()
        }
    }

    private fun refreshNavHighlight() {
        navButtons.forEach { (tab, btn) ->
            val selected = tab == activeTab
            btn.compoundDrawableTintList = android.content.res.ColorStateList.valueOf(if (selected) accentBlue else textMuted)
            btn.background = boxDrawable(
                if (selected) (if (isDark) Color.parseColor("#1D3557") else Color.parseColor("#EFF6FF")) else Color.TRANSPARENT,
                r = 10
            )
            btn.setTextColor(if (selected) accentBlue else textMuted)
            btn.typeface = if (selected) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
        }
    }

    private fun renderActiveTab() {
        if (!inWorkspace) return
        refreshNavHighlight()
        contentContainer.removeAllViews()
        val scroll = ScrollView(this).apply { isFillViewport = true }
        val page = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(18), dp(20), dp(24))
        }
        when (activeTab) {
            Section.HOME, Section.DEVICES -> renderDevicesTab(page)
            Section.MEDIA -> renderMediaTab(page)
            Section.FILES -> renderFilesTab(page)
            Section.PERMISSIONS -> renderSettingsTab(page)
            Section.SETTINGS -> {
                page.addView(sectionTitle("设置与诊断", statusMessage))
                page.addView(card {
                    addView(sectionTitle("连接状态", EntityControlManager.statusMessage))
                    addView(sectionTitle("本机版本", packageManager.getPackageInfo(packageName, 0).versionName))
                    addView(secondaryBtn("权限与电池检查") { navigate(Section.PERMISSIONS) })
                    addView(secondaryBtn("应用系统设置") {
                        startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
                    })
                })
            }
            Section.SCENES -> {
                page.addView(sectionTitle("场景与快捷键", "在电脑端的「场景与快捷键」保存布局和分配。电脑按 Ctrl + Alt + F12 可紧急收回控制。"))
                tools(page, listOf(Tool.MIRROR, Tool.TOUCH, Tool.STYLUS, Tool.PAD))
            }
            else -> {
                page.addView(sectionTitle(activeTab.title, currentHost()?.alias ?: "请先配对电脑"))
                tools(page, Tool.entries.filter { activeTab == Section.ALL || it.section == activeTab })
            }
        }
        scroll.addView(page)
        contentContainer.addView(scroll, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT
        ))
    }

    private fun sectionTitle(title: String, subtitle: String? = null): View = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        setPadding(0, 0, 0, dp(12))
        addView(TextView(this@MainActivity).apply {
            text = title
            textSize = 18f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(textPrimary)
        })
        if (!subtitle.isNullOrBlank()) {
            addView(TextView(this@MainActivity).apply {
                text = subtitle
                textSize = 12f
                setTextColor(textMuted)
                setPadding(0, dp(3), 0, 0)
            })
        }
    }

    private fun card(content: LinearLayout.() -> Unit): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = boxDrawable(bgCard, borderCol, 12)
        setPadding(dp(16), dp(14), dp(16), dp(14))
        layoutParams = LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT
        ).apply { bottomMargin = dp(12) }
        content()
    }

    private fun primaryBtn(label: String, onClick: () -> Unit): Button = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 12f
        setTextColor(Color.WHITE)
        background = boxDrawable(accentBlue, r = 8)
        setPadding(dp(14), dp(8), dp(14), dp(8))
        setOnClickListener { onClick() }
    }

    private fun secondaryBtn(label: String, onClick: () -> Unit): Button = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 12f
        setTextColor(textPrimary)
        background = boxDrawable(bgSub, borderCol, 8)
        setPadding(dp(14), dp(8), dp(14), dp(8))
        setOnClickListener { onClick() }
    }

    private fun pill(text: String, color: Int): TextView = TextView(this).apply {
        this.text = text
        textSize = 11f
        setTextColor(color)
        background = boxDrawable(Color.argb(28, Color.red(color), Color.green(color), Color.blue(color)), r = 6)
        setPadding(dp(8), dp(3), dp(8), dp(3))
    }

    // ==================== 1. 设备页 ====================
    private fun renderDevicesTab(page: LinearLayout) {
        val hosts = HostStore.list(this)
        val group = HostStore.signedGroup(this)
        val groupLabel = group?.let { "${it.optString("group_name", "Home Studio")} · v${it.optInt("roster_version", 1)}" }
            ?: "未加入设备组"

        val topRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(12))
        }
        topRow.addView(sectionTitle(activeTab.title, "$groupLabel · $statusMessage"), LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        topRow.addView(primaryBtn("配对新电脑") { showPairDialog() })
        page.addView(topRow)

        // 电脑控制本机 —— 独立开关卡片（不是整页锁定）
        val host = currentHost()
        page.addView(card {
            val row = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val info = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            info.addView(TextView(this@MainActivity).apply {
                text = "上线 / 离线"
                textSize = 14f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            val accOk = TunaKvmAccessibilityService.isRunning()
            val detail = when {
                !accOk -> "接收键鼠需要启用无障碍服务"
                EntityControlManager.enabled && EntityControlManager.connected ->
                    "${EntityControlManager.statusMessage}（离开前台即释放）"
                EntityControlManager.enabled -> EntityControlManager.statusMessage
                else -> "上线后自动重连，仅在前台接收控制"
            }
            info.addView(TextView(this@MainActivity).apply {
                text = detail
                textSize = 12f
                setTextColor(if (EntityControlManager.connected) statusGreen else textMuted)
                setPadding(0, dp(3), dp(12), 0)
            })
            row.addView(info, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))

            val toggle = Switch(this@MainActivity).apply {
                isChecked = EntityControlManager.wanted(this@MainActivity)
                setOnCheckedChangeListener { _, checked ->
                    if (checked) {
                        if (host == null) {
                            isChecked = false
                            statusMessage = "请先配对一台电脑"
                            renderActiveTab()
                            return@setOnCheckedChangeListener
                        }
                        EntityControlManager.start(this@MainActivity, host)
                    } else {
                        EntityControlManager.stop(this@MainActivity)
                    }
                }
            }
            row.addView(toggle)
            addView(row)
        })

        if (activeTab == Section.HOME) {
            page.addView(sectionTitle("常用工具", host?.alias ?: "尚未选择电脑"))
            tools(page, Tool.shortcuts)
            page.addView(secondaryBtn("查看全部功能") { navigate(Section.ALL) })
            page.addView(secondaryBtn("检查权限与电池优化") { navigate(Section.PERMISSIONS) })
            return
        }
        // 设备列表
        if (hosts.isEmpty()) {
            page.addView(card {
                addView(TextView(this@MainActivity).apply {
                    text = "暂无已配对电脑，请点击右上角「配对新电脑」输入局域网 IP 和配对密钥。"
                    textSize = 13f
                    setTextColor(textMuted)
                })
            })
            return
        }

        hosts.forEach { h ->
            val isSelected = h.fingerprint == selectedHostFp
            page.addView(card {
                if (isSelected) background = boxDrawable(bgCard, accentBlue, 12)
                val row = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                }
                val meta = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
                val titleRow = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                }
                titleRow.addView(TextView(this@MainActivity).apply {
                    text = h.alias
                    textSize = 15f
                    typeface = Typeface.DEFAULT_BOLD
                    setTextColor(textPrimary)
                })
                if (isSelected) {
                    titleRow.addView(pill("当前目标", accentBlue).apply {
                        layoutParams = LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.WRAP_CONTENT,
                            LinearLayout.LayoutParams.WRAP_CONTENT
                        ).apply { marginStart = dp(8) }
                    })
                }
                meta.addView(titleRow)
                meta.addView(TextView(this@MainActivity).apply {
                    text = "${h.address} · 指纹 ${h.fingerprint.take(12)}…"
                    textSize = 11f
                    setTextColor(textMuted)
                    setPadding(0, dp(3), 0, 0)
                })
                row.addView(meta, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))

                if (!isSelected) {
                    row.addView(secondaryBtn("设为目标") {
                        selectedHostFp = h.fingerprint
                        HostStore.setLastConnected(this@MainActivity, h.fingerprint)
                        renderActiveTab()
                    })
                } else {
                    row.addView(primaryBtn("进入工作空间") {
                        activeTab = Section.ALL
                        renderActiveTab()
                    })
                }
                addView(row)
            })
        }
    }

    // ==================== 2. 工作空间页（Alpha 3 UU 风格重构） ====================
    private fun navigate(target: Section) {
        activeTab = target
        renderActiveTab()
    }

    private fun tools(page: LinearLayout, items: List<Tool>) {
        val count = when {
            BuildConfig.HD && resources.configuration.screenWidthDp >= 900 -> 3
            resources.configuration.screenWidthDp >= (if (BuildConfig.HD) 500 else 380) -> 2
            else -> 1
        }
        items.chunked(count).forEach { group ->
            val row = LinearLayout(this)
            repeat(count) { index ->
                val tool = group.getOrNull(index)
                val tile = if (tool == null) View(this) else card {
                    addView(TextView(this@MainActivity).apply {
                        text = tool.title
                        setTextColor(textPrimary)
                        textSize = 15f
                        typeface = Typeface.DEFAULT_BOLD
                        setCompoundDrawablesRelativeWithIntrinsicBounds(tool.icon, 0, 0, 0)
                        compoundDrawableTintList = android.content.res.ColorStateList.valueOf(accentBlue)
                        compoundDrawablePadding = dp(10)
                    })
                    addView(TextView(this@MainActivity).apply {
                        text = tool.hint
                        setTextColor(textMuted)
                        textSize = 12f
                        setPadding(0, dp(8), 0, 0)
                    })
                    setOnClickListener { openTool(tool) }
                }
                row.addView(tile, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                    rightMargin = dp(8)
                    bottomMargin = dp(10)
                })
            }
            page.addView(row, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
    }

    private fun openTool(tool: Tool) {
        val host = currentHost()
        when (tool) {
            Tool.CONTROL -> navigate(Section.DEVICES)
            Tool.MIRROR -> launchWorkspace(host,"mirror")
            Tool.EXTEND -> launchWorkspace(host,"extend")
            Tool.PAD -> launchWorkspace(host,"pad")
            Tool.STYLUS -> launchWorkspace(host,"stylus")
            Tool.PEN -> startActivity(Intent(this, PenSettingsActivity::class.java))
            Tool.TOUCH, Tool.ANNOTATE -> {
                if (host == null && tool == Tool.TOUCH) return navigate(Section.DEVICES)
                val screen = if (tool == Tool.TOUCH) RemoteTouchpadActivity::class.java else ScreenAnnotationActivity::class.java
                startActivity(Intent(this, screen)
                    .putExtra("host_alias", host?.alias.orEmpty())
                    .putExtra("host_address", host?.address.orEmpty())
                    .putExtra("host_cert", host?.certPath.orEmpty()))
            }
            Tool.CAMERA -> if (host == null) navigate(Section.DEVICES) else startActivity(
                Intent(this, CameraBridgeActivity::class.java)
                    .putExtra("host_alias", host.alias)
                    .putExtra("camera_peer", host.fingerprint)
            )
            Tool.MIC, Tool.SPEAKER -> navigate(Section.MEDIA)
            Tool.FILE, Tool.TEXT -> navigate(Section.FILES)
            Tool.USB -> wiredDialog()
            Tool.BLUETOOTH -> openBluetooth()
        }
    }

    private fun openBluetooth() {
        if (Build.VERSION.SDK_INT < 28) {
            Toast.makeText(this, "蓝牙 HID 需要 Android 9 及以上", Toast.LENGTH_LONG).show()
        } else startActivity(Intent(this, BluetoothPadActivity::class.java))
    }

    private fun wiredDialog() {
        val links = WiredRoute.available()
        val host = currentHost()
        val input = EditText(this).apply {
            hint = "电脑 USB 网卡 IPv4 地址"
            setSingleLine()
        }
        val details = links.joinToString("\n") { "${it.name} · ${it.ip}/${it.prefix}" }
        val dialog = AlertDialog.Builder(this).setTitle("USB 有线直连")
            .setMessage("用数据线连接电脑，在系统网络设置打开 USB 网络共享。无需 USB 调试。\n\n" +
                details.ifBlank { "未检测到活动 USB 网络接口，请开启后返回重试。" } +
                "\n\n" + if (host == null) "输入电脑端地址开始配对。" else "切换 ${host.alias} 的首选地址，保留原证书和备用地址。")
            .setView(input)
            .setNeutralButton("网络设置") { _, _ ->
                runCatching { startActivity(Intent(Settings.ACTION_WIRELESS_SETTINGS)) }
                    .onFailure { startActivity(Intent(Settings.ACTION_SETTINGS)) }
            }
            .setPositiveButton(if (host == null) "配对" else "切换地址", null)
            .setNegativeButton("取消",null).show()
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            val ip=input.text.toString().trim()
            if (WiredRoute.available().none { it.accepts(ip) }) {
                input.error="请填写与本机 USB 网卡同网段的电脑地址"
                return@setOnClickListener
            }
            if (host == null) { dialog.dismiss();showPairDialog(ip);return@setOnClickListener }
            if (host.groupId.isNotEmpty()) {input.error="组内地址由服务器管理，请使用直接配对的电脑";return@setOnClickListener}
            if (FeatureSession.busy() || MediaBridgeManager.isAnyActive()) {input.error="请先结束当前媒体或投屏会话";return@setOnClickListener}
            val address="$ip:${host.address.substringAfterLast(':', "24872")}"
            val restart=EntityControlManager.enabled && EntityControlManager.hostFingerprint==host.fingerprint
            if (restart) EntityControlManager.stop(this,false)
            HostStore.updateAddress(this,host.fingerprint,address)
            if (restart) EntityControlManager.start(this,host.copy(address=address))
            statusMessage="已设置首选地址 $address，连接状态以握手结果为准"
            Toast.makeText(this,statusMessage,Toast.LENGTH_LONG).show()
            dialog.dismiss();renderActiveTab()
        }
    }

    private fun launchWorkspace(host: SavedHost?, mode: String) {
        if (host == null) {
            statusMessage = "请先配对并选择一台电脑"
            activeTab = Section.DEVICES
            renderActiveTab()
            return
        }
        startActivity(
            Intent(this, DisplaySessionActivity::class.java)
                .putExtra("host_alias", host.alias)
                .putExtra("host_address", host.address)
                .putExtra("host_cert", host.certPath)
                .putExtra("initial_mode", mode)
        )
    }

    // ==================== 3. 媒体页 ====================
    private fun renderMediaTab(page: LinearLayout) {
        val host = currentHost()
        val targetName = host?.alias ?: "未选择电脑"
        page.addView(sectionTitle("媒体管理", "独立控制麦克风、扬声器与摄像头方向；已启动的音频服务支持退到后台保活运行"))

        // 1. 麦克风：平板 -> 电脑
        page.addView(card {
            val row = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this@MainActivity).apply {
                text = "麦克风共享（Android 本机 → $targetName）"
                textSize = 14f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            val micGranted = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
            col.addView(TextView(this@MainActivity).apply {
                text = if (MediaBridgeManager.micActive)
                    "发送中 · 48kHz 双声道 PCM → $targetName（注：主机端需安装虚拟麦克风设备才能被系统录音应用识别）"
                else if (!micGranted)
                    "未授予麦克风权限 · 开启时将触发系统授权"
                else
                    "待机 · 仅传输 48kHz PCM 音频流至目标电脑"
                textSize = 12f
                setTextColor(if (MediaBridgeManager.micActive) statusGreen else textMuted)
                setPadding(0, dp(4), dp(12), 0)
            })
            row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(Switch(this@MainActivity).apply {
                isChecked = MediaBridgeManager.micActive
                setOnCheckedChangeListener { _, checked ->
                    if (checked) {
                        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                            isChecked = false
                            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 74)
                            return@setOnCheckedChangeListener
                        }
                        if (host == null) { isChecked = false; return@setOnCheckedChangeListener }
                        MediaBridgeManager.setMic(this@MainActivity, host, true)
                    } else if (host != null) {
                        MediaBridgeManager.setMic(this@MainActivity, host, false)
                    }
                }
            })
            addView(row)
        })

        // 2. 扬声器：电脑 -> 平板
        page.addView(card {
            val row = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this@MainActivity).apply {
                text = "扬声器接收（$targetName → Android 本机扬声器）"
                textSize = 14f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            col.addView(TextView(this@MainActivity).apply {
                text = if (MediaBridgeManager.speakerActive)
                    "播放中 · 已接收 ${MediaBridgeManager.receivedFrames} 音频块（${if (MediaBridgeManager.speakerMuted) "已静音" else "正常输出"}）"
                else
                    "待机 · 开启后可接收目标电脑系统声音并在后台持续播放"
                textSize = 12f
                setTextColor(if (MediaBridgeManager.speakerActive) statusGreen else textMuted)
                setPadding(0, dp(4), dp(12), 0)
            })
            row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(Switch(this@MainActivity).apply {
                isChecked = MediaBridgeManager.speakerActive
                setOnCheckedChangeListener { _, checked ->
                    if (host == null) { isChecked = false; return@setOnCheckedChangeListener }
                    MediaBridgeManager.setSpeaker(this@MainActivity, host, checked)
                }
            })
            addView(row)
            if (MediaBridgeManager.speakerActive) {
                val actions = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    setPadding(0, dp(10), 0, 0)
                }
                actions.addView(secondaryBtn(if (MediaBridgeManager.speakerMuted) "取消静音" else "静音") {
                    MediaBridgeManager.toggleMute()
                })
                addView(actions)
            }
        })

        // 3. 摄像头共享：平板 -> 电脑
        page.addView(card {
            val row = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this@MainActivity).apply {
                text = "摄像头共享（Android 本机摄像头 → $targetName）"
                textSize = 14f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            val camGranted = checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
            col.addView(TextView(this@MainActivity).apply {
                text = if (camGranted)
                    "摄像头权限已授权 · 打开后可手动发送到电脑媒体页，离开相机即停止"
                else
                    "未授予摄像头权限 · 点击右侧进入摄像头页并触发系统授权"
                textSize = 12f
                setTextColor(textMuted)
                setPadding(0, dp(4), dp(12), 0)
            })
            row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(primaryBtn("打开摄像头") {
                startActivity(
                    Intent(this@MainActivity, CameraBridgeActivity::class.java)
                        .putExtra("host_alias", targetName)
                        .putExtra("camera_peer", host?.fingerprint)
                )
            })
            addView(row)
        })
    }

    // ==================== 4. 文件与剪贴板页 ====================
    private fun renderFilesTab(page: LinearLayout) {
        val host = currentHost()
        page.addView(sectionTitle("文件与剪贴板", "向已上线的电脑发送文本或单个本地文件，电脑粘贴时按需读取"))
        page.addView(card {
            addView(TextView(this@MainActivity).apply {
                text = "当前目标：${host?.alias ?: "未选择电脑"}"
                textSize = 14f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            addView(TextView(this@MainActivity).apply {
                text = "开启「电脑控制本机」并连接后，在此页面点击发送。仅点击时读取文本。"
                textSize = 12f
                setTextColor(textMuted)
                setPadding(0, dp(6), 0, dp(10))
            })
            addView(android.widget.Button(this@MainActivity).apply {
                text = "发送当前剪贴板文本到电脑"
                setOnClickListener {
                    val message = runCatching {
                        check(hasWindowFocus()) { "请先回到应用前台" }
                        val target = host ?: error("请先选择电脑")
                        val manager = getSystemService(ClipboardManager::class.java)
                        val clip = manager.primaryClip
                        val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
                        check(!text.isNullOrEmpty()) { "没有可读取的文本" }
                        check(text.length <= 4*1024*1024 && !text.contains('\u0000')) { "文本过长或含空字符" }
                        check(EntityControlManager.sendText(target.fingerprint, text)) { "请确认所选电脑的「电脑控制本机」已连接" }
                        "文本已提交，等待电脑应用"
                    }.getOrElse { it.message ?: "发送失败" }
                    android.widget.Toast.makeText(this@MainActivity, message, android.widget.Toast.LENGTH_SHORT).show()
                }
            })
            addView(secondaryBtn("选择文件发送到电脑") {
                if (host == null || !EntityControlManager.connected || EntityControlManager.hostFingerprint != host.fingerprint) {
                    Toast.makeText(this@MainActivity, "请先上线并连接目标电脑", Toast.LENGTH_SHORT).show()
                } else {
                    fileTarget = host.fingerprint
                    startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = "*/*"
                    }, 815)
                }
            })
        })
    }

    private var fileTarget: String? = null
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != 815) return
        val target = fileTarget ?: return
        fileTarget = null
        val uri = data?.data ?: return
        if (resultCode != RESULT_OK || uri.scheme != "content") return
        Thread {
            val result = runCatching {
                val col = android.provider.OpenableColumns.DISPLAY_NAME
                val name = contentResolver.query(uri, arrayOf(col), null, null, null)?.use {
                    if (it.moveToFirst()) it.getString(0) else null
                } ?: error("无法读取文件名")
                contentResolver.openFileDescriptor(uri, "r")?.use {
                    check(EntityControlManager.sendFile(target, name, it.fd)) { "请检查目标连接" }
                } ?: error("无法打开所选文件")
                "文件已提交，请保持在线并在电脑文件夹粘贴"
            }.getOrElse { "发送失败，请选择本地文件并检查连接" }
            runOnUiThread { if (!isDestroyed) Toast.makeText(this, result, Toast.LENGTH_LONG).show() }
        }.start()
    }

    // ==================== 5. 权限与设置页 ====================
    private fun renderSettingsTab(page: LinearLayout) {
        page.addView(sectionTitle("权限与设置", "所有权限均读取自系统真实状态，点击未授权项直接跳转对应系统授权页"))

        val accOk = TunaKvmAccessibilityService.isRunning()
        val micOk = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        val camOk = checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
        val notifOk = getSystemService(NotificationManager::class.java).areNotificationsEnabled()
        val batteryOk = getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)
        val wired = WiredRoute.available().isNotEmpty()

        data class PermItem(val name: String, val desc: String, val ok: Boolean, val stateText: String, val onClick: () -> Unit)
        val perms = listOf(
            PermItem("无障碍服务", "用于「电脑控制本机」模式注入键鼠点击、滑动与返回", accOk, if (accOk) "已授权" else "需要用户操作") {
                startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
            },
            PermItem("麦克风权限", "用于将平板麦克风音频发送给电脑", micOk, if (micOk) "已授权" else "未授权") {
                if (!micOk) requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 74)
            },
            PermItem("摄像头权限", "用于前置/后置摄像头采集预览与共享", camOk, if (camOk) "已授权" else "未授权") {
                if (!camOk) requestPermissions(arrayOf(Manifest.permission.CAMERA), 88)
            },
            PermItem("通知与前台保活", "用于在应用退到后台时保持连接与音频媒体运行", notifOk, if (notifOk) "已授权" else "未授权") {
                if (!notifOk && Build.VERSION.SDK_INT >= 33) {
                    requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 75)
                } else {
                    startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName))
                }
            },
            PermItem("忽略电池优化", "防止本机息屏或退到后台后断开 QUIC 连接", batteryOk, if (batteryOk) "已授权" else "需要用户操作") {
                startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
            },
            PermItem("USB 网络", "使用数据线和系统网络共享，无需开启 USB 调试", wired, if (wired) "网卡已就绪" else "无网卡") {
                wiredDialog()
            }
        )

        perms.forEach { item ->
            page.addView(card {
                val row = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                }
                val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
                col.addView(TextView(this@MainActivity).apply {
                    text = item.name
                    textSize = 14f
                    typeface = Typeface.DEFAULT_BOLD
                    setTextColor(textPrimary)
                })
                col.addView(TextView(this@MainActivity).apply {
                    text = item.desc
                    textSize = 11f
                    setTextColor(textMuted)
                    setPadding(0, dp(2), dp(10), 0)
                })
                row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                row.addView(pill(item.stateText, if (item.ok) statusGreen else statusAmber))
                if (!item.ok) {
                    row.addView(secondaryBtn("去授权") {
                        runCatching { item.onClick() }
                    }.apply {
                        layoutParams = LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.WRAP_CONTENT,
                            LinearLayout.LayoutParams.WRAP_CONTENT
                        ).apply { marginStart = dp(8) }
                    })
                }
                addView(row)
            })
        }

        page.addView(card {
            val fp = HostStore.localFingerprint(this@MainActivity)
            addView(TextView(this@MainActivity).apply {
                text = "本机身份与版本"
                textSize = 13f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            val pkgInfo = runCatching { packageManager.getPackageInfo(packageName, 0) }.getOrNull()
            val verName = pkgInfo?.versionName ?: "0.0.3-rescue"
            val verCode = if (android.os.Build.VERSION.SDK_INT >= 28) pkgInfo?.longVersionCode ?: 0L else @Suppress("DEPRECATION") (pkgInfo?.versionCode?.toLong() ?: 0L)
            addView(TextView(this@MainActivity).apply {
                text = "版本：v$verName (versionCode $verCode)\n证书指纹：${fp.take(32)}…"
                textSize = 11f
                setTextColor(textMuted)
                setPadding(0, dp(4), 0, 0)
            })
        })
    }

    private fun showPairDialog(initialIp: String = "") {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(8))
        }
        val ipInput = EditText(this).apply { setText(initialIp);hint = "对方局域网 IP（例如 192.168.1.101）" }
        val keyInput = EditText(this).apply { hint = "双方一致的连接密钥" }
        val aliasInput = EditText(this).apply { hint = "备注名称（可选，如 PC1）" }
        box.addView(ipInput)
        box.addView(keyInput)
        box.addView(aliasInput)
        AlertDialog.Builder(this)
            .setTitle("SPAKE2 安全配对新电脑")
            .setView(box)
            .setPositiveButton("开始配对") { _, _ ->
                val ip = ipInput.text.toString().trim()
                val key = keyInput.text.toString().trim()
                val alias = aliasInput.text.toString().trim().ifBlank { ip }
                if (ip.isBlank() || key.isBlank()) return@setPositiveButton
                statusMessage = "正在与 $ip 进行 SPAKE2 双向互验…"
                renderActiveTab()
                Thread {
                    val certFile = File(HostStore.peersDir(this), "pair_${System.currentTimeMillis()}.der")
                    val req = JSONObject()
                        .put("identity_dir", HostStore.identityDir(this).absolutePath)
                        .put("address", if (ip.contains(':')) ip else "$ip:24872")
                        .put("secret_key", key)
                        .put("cert_out", certFile.absolutePath)
                    val res = runCatching { JSONObject(NativeBridge.pairWithKey(req.toString())) }.getOrNull()
                    runOnUiThread {
                        val fp = res?.optString("fingerprint").orEmpty()
                        if (fp.isNotBlank() && certFile.isFile) {
                            val addr = if (ip.contains(':')) ip else "$ip:24872"
                            HostStore.save(this, SavedHost(fp, alias, addr, certFile.absolutePath))
                            selectedHostFp = fp
                            HostStore.setLastConnected(this, fp)
                            statusMessage = "已成功配对 $alias"
                        } else {
                            statusMessage = "配对失败：${res?.optString("error") ?: "请确认对方已开启配对"}"
                        }
                        renderActiveTab()
                    }
                }.start()
            }
            .setNegativeButton("取消", null)
            .show()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        renderActiveTab()
    }
}
