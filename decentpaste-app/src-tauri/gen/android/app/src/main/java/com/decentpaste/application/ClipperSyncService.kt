package com.decentpaste.application

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import android.util.Base64
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.security.MessageDigest
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.io.OutputStream

/**
 * Foreground service that keeps Clipper syncing while the UI is closed.
 *
 * - Keeps the process (and the Rust P2P core inside it) alive.
 * - Holds a Wi-Fi multicast lock so mDNS discovery keeps working.
 * - Owns the Android clipboard: writes content received from paired devices and
 *   forwards copies captured by [ClipboardReadActivity] to the Rust core over a
 *   Unix socket in the app's private data directory (see android_bridge.rs).
 */
class ClipperSyncService : Service() {

    companion object {
        private const val TAG = "ClipperSync"
        private const val CHANNEL_ID = "clipper_sync"
        private const val NOTIFICATION_ID = 1001
        private const val SOCKET_NAME = "clipper.sock"
        const val ACTION_STOP = "com.decentpaste.application.STOP_SYNC"
        private const val PREFS = "clipper"
        private const val PREF_ENABLED = "background_sync"

        @Volatile
        private var instance: ClipperSyncService? = null

        fun isEnabled(context: Context): Boolean =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(PREF_ENABLED, true)

        fun setEnabled(context: Context, enabled: Boolean) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                .putBoolean(PREF_ENABLED, enabled).apply()
        }

        fun start(context: Context) {
            if (!isEnabled(context)) return
            try {
                ContextCompat.startForegroundService(context, Intent(context, ClipperSyncService::class.java))
            } catch (e: Exception) {
                Log.w(TAG, "Could not start sync service", e)
            }
        }

        /** Called with text read from the clipboard while Clipper had focus. */
        fun submitCopy(text: String) {
            instance?.sendCopy(text)
        }

        /** Called with encoded PNG/JPEG bytes read from the clipboard. */
        fun submitImage(bytes: ByteArray) {
            instance?.sendImage(bytes)
        }

        /** True when the Rust core is running and can take content to send. */
        fun isConnected(): Boolean = instance?.output != null

        /**
         * An image the user explicitly shared with Clipper: always sent, even if
         * it equals the last copy (the peer's clipboard may have changed since).
         */
        fun submitSharedImage(bytes: ByteArray): Boolean {
            val service = instance ?: return false
            if (service.output == null) return false
            service.sendImage(bytes, force = true)
            return true
        }

        fun fileProviderAuthority(context: Context) = "${context.packageName}.fileprovider"
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private var multicastLock: WifiManager.MulticastLock? = null
    @Volatile private var running = false
    @Volatile private var output: OutputStream? = null
    @Volatile private var socket: LocalSocket? = null
    /** Last text this service wrote or sent; copies equal to it are echoes. */
    @Volatile private var lastText: String? = null
    /** SHA-256 of the last image written or sent, for the same reason. */
    @Volatile private var lastImageHash: String? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        createChannel()
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        } else 0
        ServiceCompat.startForeground(this, NOTIFICATION_ID, buildNotification(), type)

        val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        multicastLock = wifi.createMulticastLock("clipper-mdns").apply {
            setReferenceCounted(false)
            acquire()
        }

        running = true
        Thread(::bridgeLoop, "clipper-bridge").start()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            setEnabled(this, false)
            stopSelf()
        }
        // The Rust core only runs after the app UI has been opened and unlocked,
        // so a restart without it would be useless.
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        instance = null
        try { socket?.close() } catch (_: Exception) {}
        multicastLock?.release()
        super.onDestroy()
    }

    private fun bridgeLoop() {
        while (running) {
            val path = socketCandidates().firstOrNull { it.exists() }
            if (path == null) {
                Thread.sleep(2000)
                continue
            }
            try {
                val s = LocalSocket()
                s.connect(LocalSocketAddress(path.absolutePath, LocalSocketAddress.Namespace.FILESYSTEM))
                socket = s
                output = s.outputStream
                Log.i(TAG, "Connected to Rust core")
                val reader = BufferedReader(InputStreamReader(s.inputStream, Charsets.UTF_8))
                while (running) {
                    val line = reader.readLine() ?: break
                    handleMessage(line)
                }
            } catch (e: Exception) {
                Log.d(TAG, "Bridge connection ended: ${e.message}")
            } finally {
                output = null
                try { socket?.close() } catch (_: Exception) {}
                socket = null
            }
            if (running) Thread.sleep(2000)
        }
    }

    private fun socketCandidates(): List<File> = listOfNotNull(
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) File(dataDir, SOCKET_NAME) else null,
        File(applicationInfo.dataDir, SOCKET_NAME),
        File(filesDir, SOCKET_NAME),
    )

    private fun handleMessage(line: String) {
        val msg = try { JSONObject(line) } catch (_: Exception) { return }
        val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        when (msg.optString("t")) {
            "write" -> {
                val text = msg.optString("text")
                lastText = text
                mainHandler.post { clipboard.setPrimaryClip(ClipData.newPlainText("Clipper", text)) }
            }
            "image" -> {
                val file = File(msg.optString("path"))
                if (!file.exists()) return
                lastImageHash = sha256(file.readBytes())
                lastText = null
                val uri = FileProvider.getUriForFile(this, fileProviderAuthority(this), file)
                mainHandler.post {
                    clipboard.setPrimaryClip(ClipData.newUri(contentResolver, "Clipper image", uri))
                }
            }
            "clear" -> {
                lastText = null
                lastImageHash = null
                mainHandler.post {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) clipboard.clearPrimaryClip()
                    else clipboard.setPrimaryClip(ClipData.newPlainText("", ""))
                }
            }
        }
    }

    private fun sendCopy(text: String) {
        if (text.isEmpty() || text == lastText) return
        lastText = text
        lastImageHash = null
        sendJson(JSONObject().put("t", "copy").put("text", text))
    }

    private fun sendImage(bytes: ByteArray, force: Boolean = false) {
        val hash = sha256(bytes)
        if (hash == lastImageHash && !force) return
        lastImageHash = hash
        lastText = null
        val json = JSONObject().put("t", "copyimage").put("data", Base64.encodeToString(bytes, Base64.NO_WRAP))
        if (force) json.put("force", true)
        sendJson(json)
    }

    private fun sendJson(json: JSONObject) {
        val out = output ?: return
        Thread {
            try {
                val line = json.toString() + "\n"
                synchronized(this) {
                    out.write(line.toByteArray(Charsets.UTF_8))
                    out.flush()
                }
            } catch (e: Exception) {
                Log.w(TAG, "Failed to send to Rust core", e)
            }
        }.start()
    }

    private fun sha256(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val channel = NotificationChannel(CHANNEL_ID, "Clipboard sync", NotificationManager.IMPORTANCE_LOW).apply {
            description = "Keeps clipboard sync running in the background"
            setShowBadge(false)
        }
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification {
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val openApp = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), flags)
        val sendClipboard = PendingIntent.getActivity(this, 1, ClipboardReadActivity.intent(this), flags)
        val stop = PendingIntent.getService(
            this, 2, Intent(this, ClipperSyncService::class.java).setAction(ACTION_STOP), flags,
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle("Clipper")
            .setContentText("Clipboard sync is on")
            .setOngoing(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setContentIntent(openApp)
            .addAction(0, "Send clipboard", sendClipboard)
            .addAction(0, "Stop", stop)
            .build()
    }
}
