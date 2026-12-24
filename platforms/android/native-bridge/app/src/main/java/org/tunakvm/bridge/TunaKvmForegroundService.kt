package org.tunakvm.bridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder

class TunaKvmForegroundService : Service() {
    companion object {
        private const val CHANNEL_ID = "tunakvm_session_channel"
        private const val NOTIFICATION_ID = 24872
        const val EXTRA_HOST_LABEL = "host_label"
        const val EXTRA_DETAIL = "detail"
        const val EXTRA_WITH_MIC = "with_mic"
        const val ACTION_STOP = "org.tunakvm.bridge.ACTION_STOP_SERVICE"

        fun start(
            context: Context,
            hostLabel: String,
            detail: String = "后台保活与断线自动重连已开启",
            withMic: Boolean = false
        ) {
            val intent = Intent(context, TunaKvmForegroundService::class.java)
                .putExtra(EXTRA_HOST_LABEL, hostLabel)
                .putExtra(EXTRA_DETAIL, detail)
                .putExtra(EXTRA_WITH_MIC, withMic)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun stop(context: Context) {
            if (EntityControlManager.wanted(context) || MediaBridgeManager.isAnyActive()) return
            context.stopService(Intent(context, TunaKvmForegroundService::class.java))
        }
    }

    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val networkChanged = Runnable { EntityControlManager.networkChanged() }
    private val callback = object:android.net.ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network:android.net.Network) {
            main.removeCallbacks(networkChanged)
            main.postDelayed(networkChanged,250)
        }
    }
    override fun onCreate() {
        super.onCreate()
        getSystemService(android.net.ConnectivityManager::class.java).registerDefaultNetworkCallback(callback)
    }
    override fun onDestroy() {
        runCatching { getSystemService(android.net.ConnectivityManager::class.java).unregisterNetworkCallback(callback) }
        main.removeCallbacks(networkChanged)
        super.onDestroy()
    }
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            EntityControlManager.stop(this)
            MediaBridgeManager.stopAll(this)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }

        val label = intent?.getStringExtra(EXTRA_HOST_LABEL).orEmpty().ifBlank { "局域网主机" }
        val detail = intent?.getStringExtra(EXTRA_DETAIL).orEmpty().ifBlank { "后台连接与媒体服务运行中" }
        val withMic = intent?.getBooleanExtra(EXTRA_WITH_MIC, false) == true
        ensureChannel()

        val launchIntent = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val pending = PendingIntent.getActivity(
            this,
            0,
            launchIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val stopIntent = Intent(this, TunaKvmForegroundService::class.java).setAction(ACTION_STOP)
        val stopPending = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        val notification = builder
            .setContentTitle("TunaKVM · $label")
            .setContentText(detail)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentIntent(pending)
            .addAction(
                Notification.Action.Builder(
                    null,
                    "停止服务",
                    stopPending
                ).build()
            )
            .setOngoing(true)
            .build()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            var svcType = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE or
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
            if (withMic && checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                svcType = svcType or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
            }
            startForeground(NOTIFICATION_ID, notification, svcType)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
        if (intent == null) {
            EntityControlManager.restore(this)
            if (!EntityControlManager.wanted(this)) { stopSelf(); return START_NOT_STICKY }
        }
        return START_STICKY
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val mgr = getSystemService(NotificationManager::class.java)
            if (mgr.getNotificationChannel(CHANNEL_ID) == null) {
                val ch = NotificationChannel(
                    CHANNEL_ID,
                    "TunaKVM 远程连接与媒体服务",
                    NotificationManager.IMPORTANCE_LOW
                )
                ch.description = "保持 TunaKVM 后台远程控制与音频桥接稳定运行"
                mgr.createNotificationChannel(ch)
            }
        }
    }
}
