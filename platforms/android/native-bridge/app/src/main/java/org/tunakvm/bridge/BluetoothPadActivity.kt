package org.tunakvm.bridge

import android.Manifest
import android.app.Activity
import android.bluetooth.*
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.MotionEvent
import android.widget.*

@android.annotation.TargetApi(28)
class BluetoothPadActivity : Activity(), BluetoothProfile.ServiceListener {
    private val adapter get() = getSystemService(BluetoothManager::class.java)?.adapter
    private lateinit var status: TextView
    private lateinit var devices: Spinner
    private lateinit var connectButton: Button
    private var hosts = emptyList<BluetoothDevice>()
    private var target: BluetoothDevice? = null
    private var hid: BluetoothHidDevice? = null
    private var registered = false
    private var visible = false
    private var active = false
    private var held = 0

    override fun onCreate(savedInstanceState:Bundle?) {
        super.onCreate(savedInstanceState)
        val unit=resources.displayMetrics.density
        val page=LinearLayout(this).apply {
            orientation=LinearLayout.VERTICAL
            val p=(16*unit).toInt();setPadding(p,p,p,p)
        }
        page.addView(TextView(this).apply { text="蓝牙触控板";textSize=22f })
        status=TextView(this).apply { text="请先在系统蓝牙中配对电脑，然后选择电脑并连接。" }
        page.addView(status)
        devices=Spinner(this)
        page.addView(devices)
        fun row()=LinearLayout(this).also { page.addView(it) }
        fun LinearLayout.action(title:String, run:()->Unit)=Button(this@BluetoothPadActivity).also { b ->
            b.text=title;b.setOnClickListener { run() }
            addView(b,LinearLayout.LayoutParams(0,-2,1f))
        }
        row().apply {
            action("蓝牙设置") { runCatching { startActivity(Intent(Settings.ACTION_BLUETOOTH_SETTINGS)) } }
            connectButton=action("连接") { toggle() }
            action("返回") { finish() }
        }
        var x=0f;var y=0f
        val pad=TextView(this).apply {
            text="单指滑动移动鼠标";gravity=Gravity.CENTER
            setBackgroundColor(Color.rgb(225,235,251))
            setOnTouchListener { _,e ->
                when(e.actionMasked) {
                    MotionEvent.ACTION_DOWN -> { x=e.x;y=e.y }
                    MotionEvent.ACTION_MOVE -> {
                        val dx=((e.x-x)/unit).toInt();val dy=((e.y-y)/unit).toInt()
                        if(dx!=0||dy!=0){ send(dx,dy); x+=dx*unit; y+=dy*unit }
                    }
                }
                true
            }
        }
        page.addView(pad,LinearLayout.LayoutParams(-1,0,1f))
        row().apply {
            fun click(button:Int){ held=button;send();held=0;send() }
            action("左键"){ click(1) }
            action("右键"){ click(2) }
            action("上滚"){ send(wheel=1) }
            action("下滚"){ send(wheel=-1) }
        }
        setContentView(page)
    }
    private fun permitted()=Build.VERSION.SDK_INT<31 ||
        checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)==PackageManager.PERMISSION_GRANTED
    override fun onStart() {
        super.onStart();visible=true
        if(!permitted()) requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT),99)
        else prepare()
    }
    override fun onRequestPermissionsResult(code:Int,permissions:Array<out String>,results:IntArray) {
        super.onRequestPermissionsResult(code,permissions,results)
        if(code==99 && visible) prepare()
    }
    private fun prepare() {
        connectButton.isEnabled=false
        if(!permitted()){status.text="未获得附近设备权限。请在应用权限中允许蓝牙连接。";return}
        runCatching {
            val a=adapter
            if(a==null){status.text="本机没有可用蓝牙适配器";return}
            if(!a.isEnabled){status.text="请先打开蓝牙";return}
            hosts=a.bondedDevices.toList()
            devices.adapter=ArrayAdapter(this,android.R.layout.simple_spinner_dropdown_item,
                hosts.map { "${it.name ?: "已配对设备"} · ${it.address.takeLast(5)}" })
            status.text=if(hosts.isEmpty()) "请先在蓝牙设置中配对电脑" else "正在检查 HID 支持…"
            if(!a.getProfileProxy(this,this,BluetoothProfile.HID_DEVICE)) status.text="系统不支持蓝牙 HID 设备模式"
            else status.postDelayed({
                if(visible && !registered && hid==null) status.text="系统未提供 HID 设备服务，请检查蓝牙支持"
            },5000)
        }.onFailure{status.text="无法打开蓝牙，请检查权限或系统支持"}
    }
    override fun onServiceConnected(profile:Int,proxy:BluetoothProfile) {
        if(!visible || !permitted()){adapter?.closeProfileProxy(profile,proxy);return}
        val h=proxy as BluetoothHidDevice
        hid=h
        val info=BluetoothHidDeviceAppSdpSettings("TunaKVM","Touchpad","TunaKVM",BluetoothHidDevice.SUBCLASS1_MOUSE,HidMouse.descriptor)
        val callback=object:BluetoothHidDevice.Callback() {
            override fun onAppStatusChanged(pluggedDevice:BluetoothDevice?,registeredNow:Boolean) {
                if(!visible || hid!==h)return
                registered=registeredNow
                if(!registeredNow) resetConnection()
                connectButton.isEnabled=registered && hosts.isNotEmpty()
                status.text=when {
                    !registered -> "蓝牙 HID 已停用，请返回后重试"
                    hosts.isEmpty() -> "请在蓝牙设置中配对电脑"
                    else -> "已就绪，选择电脑并连接"
                }
            }
            override fun onConnectionStateChanged(device:BluetoothDevice,state:Int) {
                if(!visible || hid!==h)return
                if(device!=target){
                    if(state==BluetoothProfile.STATE_CONNECTED) runCatching { h.disconnect(device) }
                    return
                }
                active=state==BluetoothProfile.STATE_CONNECTED
                if(state==BluetoothProfile.STATE_DISCONNECTED) resetConnection()
                status.text=when(state){
                    BluetoothProfile.STATE_CONNECTED -> "蓝牙鼠标已连接，离开此页将断开"
                    BluetoothProfile.STATE_CONNECTING -> "正在连接…"
                    else -> "蓝牙连接已断开"
                }
            }
        }
        if(!runCatching { h.registerApp(info,null,null,mainExecutor,callback) }.getOrDefault(false))
            status.text="系统拒绝 HID 注册，请关闭其他蓝牙外设模拟应用后重试"
    }
    override fun onServiceDisconnected(profile:Int) {
        hid=null;registered=false;resetConnection();connectButton.isEnabled=false
        status.text="蓝牙服务已断开"
    }
    private fun resetConnection(){
        active=false;held=0;target=null;connectButton.text="连接";devices.isEnabled=true
    }
    private fun toggle() {
        if(target!=null){disconnect();status.text="已停止发送";return}
        val host=hosts.getOrNull(devices.selectedItemPosition) ?: return
        if(!registered || !permitted())return
        target=host
        if(runCatching{hid?.connect(host)==true}.getOrDefault(false)){
            connectButton.text="断开";devices.isEnabled=false;status.text="等待电脑确认连接…"
            val current=hid
            status.postDelayed({
                if(visible && !active && target===host && hid===current){
                    disconnect()
                    status.text="连接超时，请检查电脑的蓝牙设置"
                }
            },15000)
        }else{resetConnection();status.text="无法连接，请确认电脑支持蓝牙鼠标"}
    }
    private fun send(dx:Int=0,dy:Int=0,wheel:Int=0) {
        val host=target ?: return
        if(!active)return
        if(!runCatching{hid?.sendReport(host,1,HidMouse.report(held,dx,dy,wheel))==true}.getOrDefault(false)){
            status.text="发送失败，已停止控制"
            val old=target; resetConnection();runCatching{hid?.disconnect(old)}
        }
    }
    private fun disconnect(){
        val host=target
        held=0;send()
        resetConnection()
        if(host!=null)runCatching{hid?.disconnect(host)}
    }
    override fun onStop() {
        visible=false;disconnect()
        hid?.let { h ->
            runCatching{h.unregisterApp()}
            runCatching{adapter?.closeProfileProxy(BluetoothProfile.HID_DEVICE,h)}
        }
        hid=null;registered=false
        super.onStop()
    }
}
