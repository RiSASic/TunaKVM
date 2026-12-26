package org.tunakvm.bridge

internal enum class Section(val title: String, val icon: Int) {
    HOME(if (BuildConfig.HD) "平板首页" else "手机首页", R.drawable.ic_house),
    ALL("全部功能", R.drawable.ic_layout_grid),
    SCREEN("屏幕与远控", R.drawable.ic_monitor),
    INPUT("键鼠与手写", R.drawable.ic_mouse_pointer_2),
    MEDIA("摄像头与声音", R.drawable.ic_camera),
    FILES("文件与剪贴板", R.drawable.ic_files),
    USB("USB 与外设", R.drawable.ic_usb),
    DEVICES("配对与组网", R.drawable.ic_network),
    SCENES("场景与快捷键", R.drawable.ic_sliders_horizontal),
    PERMISSIONS("权限与安全", R.drawable.ic_shield_check),
    SETTINGS("设置与诊断", R.drawable.ic_settings)
}

internal enum class Tool(val section: Section, val title: String, val icon: Int, val hint: String) {
    MIRROR(Section.SCREEN, "镜像主屏", R.drawable.ic_monitor, "显示电脑画面并触控操作，无需虚拟显示驱动"),
    EXTEND(Section.SCREEN, "虚拟扩展屏", R.drawable.ic_monitor_up, "电脑端需先通过「环境检查」安装并启用虚拟显示驱动"),
    ANNOTATE(Section.SCREEN, "屏幕批注", R.drawable.ic_pencil_line, "画笔、激光、形状、文字和截图"),
    TOUCH(Section.INPUT, "触控板", R.drawable.ic_touchpad, "手势指针、滚动和键盘输入"),
    STYLUS(Section.INPUT, "数位屏", R.drawable.ic_pen_tool, "在电脑画面上直接书写，压感和倾斜需手写笔支持"),
    PAD(Section.INPUT, "数位板", R.drawable.ic_tablet, "只传笔输入，不传画面"),
    PEN(Section.INPUT, "手写笔设置", R.drawable.ic_sliders_horizontal, "调整笔压曲线、映射与快捷操作"),
    CONTROL(Section.INPUT, "电脑控制本机", R.drawable.ic_keyboard, "开启无障碍并上线，在此应用前台接收电脑键鼠"),
    CAMERA(Section.MEDIA, "摄像头共享", R.drawable.ic_camera, "在预览页点「开始发送」，电脑端选「摄像头与声音 → 打开独立预览」"),
    MIC(Section.MEDIA, "麦克风", R.drawable.ic_mic, "将本机拾音发送至电脑"),
    SPEAKER(Section.MEDIA, "扬声器", R.drawable.ic_volume_2, "用本机播放电脑系统声音"),
    FILE(Section.FILES, "发送文件", R.drawable.ic_files, "选择本地文件后，在电脑文件夹粘贴"),
    TEXT(Section.FILES, "发送剪贴板", R.drawable.ic_clipboard, "仅在此页面主动发送文本"),
    USB(Section.USB, "USB 有线直连", R.drawable.ic_usb, "检测 USB 网卡并切换已配对电脑的连接地址"),
    BLUETOOTH(Section.USB, "蓝牙触控板", R.drawable.ic_touchpad, "通过蓝牙 HID 控制已配对电脑，无需局域网");

    companion object {
        val shortcuts = if (BuildConfig.HD) listOf(MIRROR, EXTEND, STYLUS, PAD, ANNOTATE, USB) else listOf(TOUCH, BLUETOOTH, USB, CAMERA, MIC, FILE)
        fun search(query: String) = entries.filter {
            val key = query.trim()
            it.title.contains(key, true) || it.section.title.contains(key, true) || it.hint.contains(key, true)
        }
    }
}
