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

/**
 * TunaKVM v0.0.3-dev-alpha2 Android 产品级主界面：
 * - 极简中性灰/石墨色/纯白深浅自适应设计，仅主操作使用统一蓝 (#2563EB)
 * - 平板横屏自动切换双栏导航（左导航栏 + 右主内容区），手机自动切换紧凑底部标签栏
 * - 五大清晰模块：设备 · 工作空间 · 媒体 · 文件 · 权限与设置
 */
class MainActivity : Activity() {
    private enum class Tab(val label: String) {
        DEVICES("设备"),
        WORKSPACES("工作空间"),
        MEDIA("媒体"),
        FILES("文件"),
        SETTINGS("权限与设置")
    }

    private var activeTab = Tab.DEVICES
    private var selectedHostFp: String = ""
    private var statusMessage: String = "就绪"
    private lateinit var contentContainer: FrameLayout
    private lateinit var navButtons: MutableMap<Tab, Button>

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
        HostStore.identityDir(this)
        val saved = HostStore.list(this)
        selectedHostFp = HostStore.getLastConnected(this)?.fingerprint.orEmpty().ifBlank { saved.firstOrNull()?.fingerprint.orEmpty() }
        navButtons = mutableMapOf()
        setContentView(buildShell())
        renderActiveTab()
    }

    override fun onResume() {
        super.onResume()
        EntityControlManager.foreground(true)
        EntityControlManager.restore(this)
        EntityControlManager.addListener(stateListener)
        MediaBridgeManager.addListener(stateListener)
        renderActiveTab()
    }

    override fun onPause() {
        EntityControlManager.removeListener(stateListener)
        EntityControlManager.foreground(false)
        MediaBridgeManager.removeListener(stateListener)
        super.onPause()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        isDark = (newConfig.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        navButtons = mutableMapOf()
        setContentView(buildShell())
        renderActiveTab()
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
        val wideLayout = widthDp >= 680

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
                    text = "TunaKVM"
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
                Tab.entries.forEach { tab ->
                    val btn = makeNavBtn(tab, true)
                    navButtons[tab] = btn
                    rail.addView(btn, LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT
                    ).apply { bottomMargin = dp(6) })
                }

                addView(rail, LinearLayout.LayoutParams(dp(208), LinearLayout.LayoutParams.MATCH_PARENT))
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
                    text = "TunaKVM"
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
                Tab.entries.forEach { tab ->
                    val btn = makeNavBtn(tab, false)
                    navButtons[tab] = btn
                    bottomBar.addView(btn, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                }
                addView(bottomBar)
            }
        }
    }

    private fun makeNavBtn(tab: Tab, isRail: Boolean): Button = Button(this).apply {
        text = tab.label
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
            btn.background = boxDrawable(
                if (selected) (if (isDark) Color.parseColor("#1D3557") else Color.parseColor("#EFF6FF")) else Color.TRANSPARENT,
                r = 10
            )
            btn.setTextColor(if (selected) accentBlue else textMuted)
            btn.typeface = if (selected) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
        }
    }

    private fun renderActiveTab() {
        refreshNavHighlight()
        contentContainer.removeAllViews()
        val scroll = ScrollView(this).apply { isFillViewport = true }
        val page = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(18), dp(20), dp(24))
        }
        when (activeTab) {
            Tab.DEVICES -> renderDevicesTab(page)
            Tab.WORKSPACES -> renderWorkspacesTab(page)
            Tab.MEDIA -> renderMediaTab(page)
            Tab.FILES -> renderFilesTab(page)
            Tab.SETTINGS -> renderSettingsTab(page)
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
        topRow.addView(sectionTitle("设备", "$groupLabel · $statusMessage"), LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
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
                !accOk -> "上线不需要无障碍，接收键鼠需开启无障碍"
                EntityControlManager.enabled && EntityControlManager.connected ->
                    "运行中 · ${EntityControlManager.hostAlias} 可直接操控本机（已接收 ${EntityControlManager.injectedEvents} 事件，离开前台即释放）"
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

        // 设备列表（紧凑信息卡片）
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
                        activeTab = Tab.WORKSPACES
                        renderActiveTab()
                    })
                }
                addView(row)
            })
        }
    }

    // ==================== 2. 工作空间页（Alpha 3 UU 风格重构） ====================
    private fun renderWorkspacesTab(page: LinearLayout) {
        val host = currentHost()
        page.addView(sectionTitle(
            "工作空间",
            if (host != null) "当前目标：${host.alias} (${host.address}) · 四大独立工作空间，退出自动释放显示与输入资源"
            else "请先在「设备」页选择或加入组网目标电脑"
        ))

        // 1. 远程屏幕（合并原镜像屏与虚拟扩展屏，统一管理目标显示器、分辨率、刷新率与画质）
        page.addView(card {
            val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this@MainActivity).apply {
                text = "1. 远程屏幕（镜像 / 虚拟扩展显示器）"
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            col.addView(TextView(this@MainActivity).apply {
                text = "统一远控显示：支持镜像本机显示器或创建独立虚拟扩展屏，支持 30/60/90/120/144 FPS、自定义码率、画面缩放与右侧悬浮操作面板"
                textSize = 12f
                setTextColor(textMuted)
                setPadding(0, dp(4), 0, dp(10))
            })
            val btnRow = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.HORIZONTAL }
            btnRow.addView(primaryBtn("镜像主屏") { launchWorkspace(host, "mirror") }, LinearLayout.LayoutParams(0, dp(38), 1f).apply { rightMargin = dp(8) })
            btnRow.addView(secondaryBtn("虚拟扩展屏") { launchWorkspace(host, "extend") }, LinearLayout.LayoutParams(0, dp(38), 1f))
            col.addView(btnRow)
            addView(col)
        })

        // 2. 数位屏 · 3. 数位板 · 4. 屏幕批注
        val items = listOf(
            Triple("2. 数位屏", "远程画面 + 全链路手写笔压感、倾斜、悬停与坐标映射（左侧工具栏默认收起）", "stylus"),
            Triple("3. 数位板", "不传输远程画面、纯黑省电工作区映射到目标显示器，专注原生压感笔输入", "pad"),
            Triple("4. 屏幕批注", "独立透明覆盖层批注工作空间（画笔/荧光笔/激光/箭头/图形/文字/截图，支持批注优先与操作优先）", "annotate")
        )

        items.forEach { (title, desc, mode) ->
            page.addView(card {
                val row = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                }
                val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
                col.addView(TextView(this@MainActivity).apply {
                    text = title
                    textSize = 15f
                    typeface = Typeface.DEFAULT_BOLD
                    setTextColor(textPrimary)
                })
                col.addView(TextView(this@MainActivity).apply {
                    text = desc
                    textSize = 12f
                    setTextColor(textMuted)
                    setPadding(0, dp(3), dp(12), 0)
                })
                row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                row.addView(primaryBtn("进入") {
                    if (mode == "annotate") {
                        startActivity(Intent(this@MainActivity, ScreenAnnotationActivity::class.java)
                            .putExtra("host_alias", host?.alias.orEmpty())
                            .putExtra("host_address", host?.address.orEmpty())
                            .putExtra("host_cert", host?.certPath.orEmpty()))
                    } else {
                        launchWorkspace(host, mode)
                    }
                })
                addView(row)
            })
        }

        // 独立 macOS 逻辑无线触控板 + 独立数位笔设置中心
        page.addView(card {
            val row = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this@MainActivity).apply {
                text = "macOS 逻辑无线触控板"
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            col.addView(TextView(this@MainActivity).apply {
                text = "独立左右键区 + 单/双/三/四指手势 + 自然惯性滚动 + 低延迟后台队列（不含媒体控件）"
                textSize = 12f
                setTextColor(textMuted)
                setPadding(0, dp(3), dp(12), 0)
            })
            row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(secondaryBtn("打开") {
                if (host == null) {
                    statusMessage = "请先选择目标电脑"
                    activeTab = Tab.DEVICES
                    renderActiveTab()
                } else {
                    startActivity(Intent(this@MainActivity, RemoteTouchpadActivity::class.java)
                        .putExtra("host_alias", host.alias)
                        .putExtra("host_address", host.address)
                        .putExtra("host_cert", host.certPath))
                }
            })
            addView(row)
        })

        page.addView(card {
            val row = LinearLayout(this@MainActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val col = LinearLayout(this@MainActivity).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this@MainActivity).apply {
                text = "数位笔设置中心（压感曲线与测试区）"
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(textPrimary)
            })
            col.addView(TextView(this@MainActivity).apply {
                text = "可拖动贝塞尔压感曲线、实时压力/倾斜/悬停测试画布、Windows Ink 与工作区域映射"
                textSize = 12f
                setTextColor(textMuted)
                setPadding(0, dp(3), dp(12), 0)
            })
            row.addView(col, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(secondaryBtn("配置") {
                startActivity(Intent(this@MainActivity, PenSettingsActivity::class.java))
            })
            addView(row)
        })
    }

    private fun launchWorkspace(host: SavedHost?, mode: String) {
        if (host == null) {
            statusMessage = "请先配对并选择一台电脑"
            activeTab = Tab.DEVICES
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
                text = "麦克风共享（Android 平板 → $targetName）"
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
                text = "扬声器接收（$targetName → Android 平板扬声器）"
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
                text = "摄像头共享（Android 平板摄像头 → $targetName）"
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
        val overlayOk = Settings.canDrawOverlays(this)
        val micOk = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        val camOk = checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
        val notifOk = getSystemService(NotificationManager::class.java).areNotificationsEnabled()
        val batteryOk = getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)
        val adbOk = Settings.Global.getInt(contentResolver, Settings.Global.ADB_ENABLED, 0) == 1

        data class PermItem(val name: String, val desc: String, val ok: Boolean, val stateText: String, val onClick: () -> Unit)
        val perms = listOf(
            PermItem("无障碍服务", "用于「电脑控制本机」模式注入键鼠点击、滑动与返回", accOk, if (accOk) "已授权" else "需要用户操作") {
                startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
            },
            PermItem("悬浮窗权限", "用于在被控模式下渲染远程鼠标光标叠加层", overlayOk, if (overlayOk) "已授权" else "需要用户操作") {
                startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:$packageName")))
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
            PermItem("忽略电池优化", "防止平板息屏或退到后台后断开 QUIC 连接", batteryOk, if (batteryOk) "已授权" else "需要用户操作") {
                startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
            },
            PermItem("USB 调试", "用于有线 ADB 隧道加速与低延迟直连", adbOk, if (adbOk) "已开启" else "未开启") {
                startActivity(Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS))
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

    private fun showPairDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(8))
        }
        val ipInput = EditText(this).apply { hint = "对方局域网 IP（例如 192.168.1.101）" }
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
