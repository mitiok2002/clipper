package io.github.mitiok2002.clipper

import android.Manifest
import android.app.DownloadManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.ContentValues
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.MediaScannerConnection
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.LocalSocket
import android.net.Network
import android.net.LocalSocketAddress
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import android.widget.Toast
import android.util.Log
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import android.util.Base64
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.os.LocaleListCompat
import org.json.JSONArray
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
        private const val OFFER_NOTIFICATION_ID = 1002
        private const val TRANSFER_NOTIFICATION_ID = 1003
        private const val FILE_SAVED_NOTIFICATION_ID = 1004
        private const val PAIRING_NOTIFICATION_ID = 1005
        private const val SOCKET_NAME = "clipper.sock"
        const val ACTION_STOP = "io.github.mitiok2002.clipper.STOP_SYNC"
        private const val ACTION_OFFER_REPLY = "io.github.mitiok2002.clipper.OFFER_REPLY"
        private const val ACTION_CANCEL_TRANSFER = "io.github.mitiok2002.clipper.CANCEL_TRANSFER"
        private const val EXTRA_OFFER_ID = "offer_id"
        private const val EXTRA_ACCEPT = "accept"
        private const val EXTRA_TRANSFER_ID = "transfer_id"
        private const val EXTRA_TRANSFER_TAG = "transfer_tag"
        private const val FILES_CHANNEL_ID = "clipper_files"
        private const val PAIRING_CHANNEL_ID = "clipper_pairing"
        private const val TRANSFER_CHANNEL_ID = "clipper_transfer"
        private const val TRANSFER_LIVE_CHANNEL_ID = "clipper_transfer_live"
        private const val TRANSFER_NOTIFY_MIN_BYTES = 1L * 1024 * 1024
        private const val SELF_CLIPBOARD_SUPPRESS_MS = 2000L
        private const val PREFS = "clipper"
        private const val PREF_ENABLED = "background_sync"

        @Volatile
        private var instance: ClipperSyncService? = null

        @Volatile
        private var lastSelfClipboardWriteAt: Long = 0L

        /** Marks a clipboard change initiated by Clipper so the accessibility service ignores SystemUI's overlay. */
        fun noteSelfClipboardWrite() {
            lastSelfClipboardWriteAt = SystemClock.elapsedRealtime()
        }

        /** True right after Clipper wrote or cleared the clipboard, while SystemUI's clipboard overlay fires. */
        fun isRecentSelfClipboardWrite(now: Long = SystemClock.elapsedRealtime()): Boolean =
            lastSelfClipboardWriteAt != 0L && now - lastSelfClipboardWriteAt in 0L..SELF_CLIPBOARD_SUPPRESS_MS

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

        /** A file the user shared with Clipper, to be saved on paired computers. */
        fun submitFile(name: String, mime: String?, bytes: ByteArray): Boolean {
            val service = instance ?: return false
            if (service.output == null) return false
            service.sendFile(name, mime, bytes)
            return true
        }

        /**
         * A shared file already copied into the app cache: the core sends it in chunks
         * (any size) and deletes the copy afterwards.
         */
        fun submitPath(
            path: String,
            name: String,
            mime: String?,
            peerIds: List<String>? = null,
        ): Boolean {
            val service = instance ?: return false
            if (service.output == null) return false
            val json = JSONObject().put("t", "sendpath").put("path", path).put("name", name)
            if (!mime.isNullOrBlank()) json.put("mime", mime)
            if (peerIds != null) json.put("peerIds", JSONArray(peerIds))
            service.sendJson(json)
            return true
        }

        fun getOnlinePeers(): List<OnlinePeer> = instance?.onlinePeers ?: emptyList()

        /** Photo access was granted or the UI came back: re-check screenshot watching. */
        fun onMediaPermissionChanged() {
            instance?.let { s -> s.mainHandler.post { s.updateWatcher() } }
        }

        /** Result from [FolderPickerActivity]: persisted SAF tree URI, or null if cancelled. */
        fun onFolderPicked(uri: String?) {
            val json = JSONObject().put("t", "folderpicked")
            if (uri != null) json.put("uri", uri)
            instance?.sendJson(json)
        }

        /** Result from [BiometricAuthActivity]: whether authentication succeeded. */
        fun onBiometricResult(ok: Boolean, error: String?) {
            val json = JSONObject().put("t", "biometricresult").put("ok", ok)
            if (error != null) json.put("error", error)
            instance?.sendJson(json)
        }

        fun reportAccessibilityStatus() {
            val svc = instance ?: return
            svc.sendJson(
                JSONObject()
                    .put("t", "accessibility")
                    .put("enabled", AccessibilityPrompt.isEnabled(svc))
                    .put("sideloaded", AccessibilityPrompt.isSideloaded(svc)),
            )
        }

        fun fileProviderAuthority(context: Context) = "${context.packageName}.fileprovider"
    }

    data class OnlinePeer(val peerId: String, val deviceName: String)

    private val mainHandler = Handler(Looper.getMainLooper())
    private var multicastLock: WifiManager.MulticastLock? = null
    @Volatile private var running = false
    @Volatile private var output: OutputStream? = null
    @Volatile private var socket: LocalSocket? = null
    @Volatile private var onlinePeers: List<OnlinePeer> = emptyList()
    /** Last text this service wrote or sent; copies equal to it are echoes. */
    @Volatile private var lastText: String? = null
    /** SHA-256 of the last image written or sent, for the same reason. */
    @Volatile private var lastImageHash: String? = null
    /** Screenshot settings from the Rust core (sent on every connect). */
    private var watchScreenshots = false
    private var screenshotsFolder = ""
    private var screenshotTarget = "clipboard"
    private var watcher: ScreenshotWatcher? = null
    private var askedForMedia = false
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    /** Addresses of the current default network; the core is told when they change. */
    @Volatile private var networkKey: String? = null
    @Volatile private var liveIslandEnabled = true
    private val notifyNetworkChange = Runnable { sendJson(JSONObject().put("t", "network")) }
    private val transferNotifyLock = Any()
    private val lastTransferNotify = HashMap<String, Pair<Long, String>>()
    private val transferStartedAt = HashMap<String, Long>()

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
        UpdateInstaller.cleanupStaleUpdates(this)
        startRustCore()
        Thread(::bridgeLoop, "clipper-bridge").start()
        watchNetworks()
    }

    /**
     * The core binds mDNS and its listener to the interfaces present when it starts, and
     * after a reboot it can start before Wi-Fi is up. Tell it whenever the default network's
     * addresses change, so it rebuilds networking and redials paired devices.
     */
    private fun watchNetworks() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
        val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onLinkPropertiesChanged(network: Network, lp: LinkProperties) {
                onNetworkState(networkKeyOf(lp))
            }

            override fun onLost(network: Network) {
                onNetworkState(null)
            }
        }
        // The callback first reports the current network: start from it so that is no change.
        networkKey = cm.activeNetwork?.let { cm.getLinkProperties(it) }?.let(::networkKeyOf)
        try {
            cm.registerDefaultNetworkCallback(callback)
            networkCallback = callback
        } catch (e: Exception) {
            Log.w(TAG, "Could not watch network changes", e)
        }
    }

    private fun networkKeyOf(lp: LinkProperties): String =
        lp.interfaceName + ":" + lp.linkAddresses.map { it.address.hostAddress }.sorted()

    private fun onNetworkState(key: String?) {
        if (key == networkKey) return
        networkKey = key
        Log.i(TAG, "Default network changed: $key")
        // Changes come in bursts (link up, then addresses): report once it settles.
        mainHandler.removeCallbacks(notifyNetworkChange)
        mainHandler.postDelayed(notifyNetworkChange, 2000)
    }

    /**
     * Starts the Rust core without the app UI (after a reboot, an update, or when
     * Android restarted the process). Does nothing if it is already running.
     */
    private fun startRustCore() {
        Thread({ ClipperCore.start(applicationContext) }, "clipper-core-start").start()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            setEnabled(this, false)
            stopSelf()
        }
        if (intent?.action == ACTION_OFFER_REPLY) {
            val id = intent.getStringExtra(EXTRA_OFFER_ID)
            if (id != null) {
                sendJson(
                    JSONObject().put("t", "offerreply").put("id", id)
                        .put("accept", intent.getBooleanExtra(EXTRA_ACCEPT, false)),
                )
                getSystemService(NotificationManager::class.java).cancel(id, OFFER_NOTIFICATION_ID)
            }
        }
        if (intent?.action == ACTION_CANCEL_TRANSFER) {
            val id = intent.getStringExtra(EXTRA_TRANSFER_ID)
            val tag = intent.getStringExtra(EXTRA_TRANSFER_TAG)
            if (!id.isNullOrEmpty()) {
                sendJson(JSONObject().put("t", "canceltransfer").put("id", id))
                if (!tag.isNullOrEmpty()) {
                    synchronized(transferNotifyLock) {
                        lastTransferNotify.remove(tag)
                        transferStartedAt.remove(tag)
                    }
                    getSystemService(NotificationManager::class.java).cancel(tag, TRANSFER_NOTIFICATION_ID)
                }
            }
        }
        // The service starts the Rust core itself, so a restart by Android is useful.
        return START_STICKY
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(notifyNetworkChange)
        networkCallback?.let {
            try {
                (getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager).unregisterNetworkCallback(it)
            } catch (_: Exception) {}
        }
        networkCallback = null
        watcher?.stop()
        watcher = null
        running = false
        onlinePeers = emptyList()
        instance = null
        try { socket?.close() } catch (_: Exception) {}
        multicastLock?.release()
        super.onDestroy()
    }

    private fun bridgeLoop() {
        while (running) {
            val path = socketCandidates().firstOrNull { it.exists() }
            if (path == null) {
                Thread.sleep(250)
                continue
            }
            try {
                val s = LocalSocket()
                s.connect(LocalSocketAddress(path.absolutePath, LocalSocketAddress.Namespace.FILESYSTEM))
                socket = s
                output = s.outputStream
                Log.i(TAG, "Connected to Rust core")
                sendJson(
                    JSONObject()
                        .put("t", "biometric")
                        .put("available", BiometricAuthActivity.isAvailable(this)),
                )
                reportAccessibilityStatus()
                sendJson(
                    JSONObject()
                        .put("t", "defaultfolder")
                        .put("path", defaultDownloadsRelativePath()),
                )
                val reader = BufferedReader(InputStreamReader(s.inputStream, Charsets.UTF_8))
                while (running) {
                    val line = reader.readLine() ?: break
                    handleMessage(line)
                }
            } catch (e: Exception) {
                Log.d(TAG, "Bridge connection ended: ${e.message}")
            } finally {
                output = null
                onlinePeers = emptyList()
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
                noteSelfClipboardWrite()
                mainHandler.post {
                    noteSelfClipboardWrite()
                    clipboard.setPrimaryClip(ClipData.newPlainText("Clipper", text))
                }
            }
            "notice" -> {
                val text = msg.optString("text")
                mainHandler.post { Toast.makeText(this, text, Toast.LENGTH_LONG).show() }
            }
            "offer" -> showOffer(
                msg.optString("id"),
                msg.optString("name"),
                msg.optLong("size"),
                msg.optString("from"),
            )
            "pairingrequest" -> showPairingRequestNotification(
                msg.optString("sessionId"),
                msg.optString("deviceName"),
            )
            "pairingcancel" -> {
                val sessionId = msg.optString("sessionId")
                if (sessionId.isNotEmpty()) {
                    getSystemService(NotificationManager::class.java).cancel(sessionId, PAIRING_NOTIFICATION_ID)
                }
            }
            "progress" -> handleTransferProgress(
                id = msg.optString("id"),
                name = msg.optString("name"),
                device = msg.optString("device"),
                direction = msg.optString("direction"),
                bytes = msg.optLong("bytes"),
                total = msg.optLong("total"),
                status = msg.optString("status"),
            )
            "pickfolder" -> mainHandler.post {
                if (!FolderPickerActivity.start(this)) onFolderPicked(null)
            }
            "biometricauth" -> {
                val title = msg.optString("title", "Clipper")
                val subtitle = msg.optString("subtitle", "")
                mainHandler.post {
                    if (!BiometricAuthActivity.start(this, title, subtitle)) {
                        onBiometricResult(false, "Cannot launch biometric prompt")
                    }
                }
            }
            "openaccessibility" -> mainHandler.post { AccessibilityPrompt.openAccessibilitySettings(this) }
            "openappinfo" -> mainHandler.post { AccessibilityPrompt.openAppInfo(this) }
            "onlinepeers" -> {
                val arr = msg.optJSONArray("peers")
                val parsed = buildList {
                    if (arr != null) {
                        for (i in 0 until arr.length()) {
                            val item = arr.optJSONObject(i) ?: continue
                            val peerId = item.optString("peerId")
                            if (peerId.isBlank()) continue
                            val deviceName = item.optString("deviceName").ifBlank { peerId }
                            add(OnlinePeer(peerId = peerId, deviceName = deviceName))
                        }
                    }
                }
                onlinePeers = parsed
            }
            "savefile" -> {
                val staged = File(msg.optString("path"))
                val name = msg.optString("name").ifBlank { "file" }
                val mime = msg.optString("mime").ifBlank { "application/octet-stream" }
                val folder = msg.optString("folder")
                val from = msg.optString("from", "")
                Thread { saveToDownloads(staged, name, mime, folder, from) }.start()
            }
            "image" -> {
                val file = File(msg.optString("path"))
                if (!file.exists()) return
                lastImageHash = sha256(file.readBytes())
                lastText = null
                val uri = FileProvider.getUriForFile(this, fileProviderAuthority(this), file)
                noteSelfClipboardWrite()
                mainHandler.post {
                    noteSelfClipboardWrite()
                    clipboard.setPrimaryClip(ClipData.newUri(contentResolver, "Clipper image", uri))
                }
            }
            "config" -> {
                val watch = msg.optBoolean("watch")
                val folder = msg.optString("folder")
                val target = msg.optString("target", "clipboard").ifBlank { "clipboard" }
                val lang = msg.optString("lang", "system")
                val theme = msg.optString("theme", "system").ifBlank { "system" }
                val island = msg.optBoolean("island", true)
                liveIslandEnabled = island
                mainHandler.post {
                    Log.i(TAG, "Screenshot settings: watch=$watch folder=$folder target=$target theme=$theme island=$island")
                    // Turning it on again is a fresh request: ask for access again.
                    if (watch && !watchScreenshots) askedForMedia = false
                    watchScreenshots = watch
                    screenshotsFolder = folder
                    screenshotTarget = target
                    updateWatcher()
                    MainActivity.applyTheme(theme)
                    try {
                        val locales = when (lang) {
                            "en", "ru" -> LocaleListCompat.forLanguageTags(lang)
                            else -> LocaleListCompat.getEmptyLocaleList()
                        }
                        if (AppCompatDelegate.getApplicationLocales() != locales) {
                            AppCompatDelegate.setApplicationLocales(locales)
                        }
                    } catch (e: Exception) {
                        Log.w(TAG, "Failed to update application locales", e)
                    }
                }
            }
            "clear" -> {
                lastText = null
                lastImageHash = null
                noteSelfClipboardWrite()
                mainHandler.post {
                    noteSelfClipboardWrite()
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) clipboard.clearPrimaryClip()
                    else clipboard.setPrimaryClip(ClipData.newPlainText("", ""))
                }
            }
            "checkupdate" -> {
                val url = msg.optString("url")
                Thread({
                    try {
                        val body = UpdateInstaller.fetchManifest(url)
                        sendJson(
                            JSONObject()
                                .put("t", "updateresult")
                                .put("ok", true)
                                .put("body", body),
                        )
                    } catch (e: Exception) {
                        Log.w(TAG, "Failed to fetch update manifest", e)
                        sendJson(
                            JSONObject()
                                .put("t", "updateresult")
                                .put("ok", false)
                                .put("error", e.message ?: "Failed to check for updates"),
                        )
                    }
                }, "clipper-update-check").start()
            }
            "installupdate" -> {
                val url = msg.optString("url")
                val sha256 = msg.optString("sha256")
                val version = msg.optString("version")
                Thread({
                    try {
                        val res = UpdateInstaller.downloadAndInstall(
                            this,
                            url,
                            sha256,
                            version,
                        ) { phase, downloadedBytes, totalBytes ->
                            val progress = JSONObject()
                                .put("t", "updateprogress")
                                .put("phase", phase)
                                .put("downloadedBytes", downloadedBytes)
                            if (totalBytes != null) progress.put("totalBytes", totalBytes)
                            sendJson(progress)
                        }
                        val reply = JSONObject()
                            .put("t", "updateinstallresult")
                            .put("ok", true)
                            .put("started", res.started)
                            .put("needsInstallPermission", res.needsInstallPermission)
                        if (res.message != null) reply.put("message", res.message)
                        sendJson(reply)
                    } catch (e: Exception) {
                        Log.w(TAG, "Failed to install update", e)
                        sendJson(
                            JSONObject()
                                .put("t", "updateinstallresult")
                                .put("ok", false)
                                .put("started", false)
                                .put("needsInstallPermission", false)
                                .put("error", e.message ?: "Failed to install update"),
                        )
                    }
                }, "clipper-update-install").start()
            }
        }
    }

    /** Main thread. Starts, restarts or stops screenshot watching per the settings. */
    private fun updateWatcher() {
        val hasPermission = ScreenshotWatcher.hasPermission(this)
        val wanted = watchScreenshots && screenshotsFolder.isNotEmpty() && hasPermission
        // Keep a running watcher that already matches, so no new screenshot is missed.
        if (!(wanted && watcher?.folder == screenshotsFolder)) {
            watcher?.stop()
            watcher = null
        }
        if (!hasPermission) {
            // Ask once per switch-on, not on every reconnect.
            if (watchScreenshots && !askedForMedia) {
                askedForMedia = true
                Log.i(TAG, "No photo access, asking")
                MediaPermissionActivity.start(this)
            }
            return
        }
        Thread {
            val folders = ScreenshotWatcher.listFolders(this)
            sendJson(JSONObject().put("t", "folders").put("list", JSONArray(folders)))
        }.start()
        if (wanted && watcher == null) {
            Log.i(TAG, "Starting screenshot watcher for $screenshotsFolder")
            watcher = ScreenshotWatcher(this, screenshotsFolder) { name, bytes ->
                when (screenshotTarget) {
                    "file" -> sendFile(name, null, bytes)
                    "both" -> {
                        sendImage(bytes, force = true)
                        sendFile(name, null, bytes)
                    }
                    else -> sendImage(bytes, force = true)
                }
            }.also { it.start() }
        }
    }

    private fun sendFile(name: String, mime: String?, bytes: ByteArray) {
        val json = JSONObject().put("t", "file").put("name", name)
            .put("data", Base64.encodeToString(bytes, Base64.NO_WRAP))
        if (!mime.isNullOrBlank()) json.put("mime", mime)
        sendJson(json)
    }

    /**
     * Avoids passing a mismatched MIME type (e.g. "text/plain" for `.md`), which
     * causes Android MediaStore / DocumentsProvider to append an extra `.txt` suffix.
     */
    private fun resolveSafeMime(name: String, mime: String): String {
        val trimmed = mime.trim()
        if (trimmed.isEmpty() || trimmed.equals("application/octet-stream", ignoreCase = true)) {
            return "application/octet-stream"
        }
        val dot = name.lastIndexOf('.')
        if (dot <= 0 || dot == name.length - 1) {
            return "application/octet-stream"
        }
        val ext = name.substring(dot + 1).lowercase()
        val expected = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
        return if (expected != null && expected.equals(trimmed, ignoreCase = true)) {
            trimmed
        } else {
            "application/octet-stream"
        }
    }

    private fun resolveOpenMime(name: String, fallbackMime: String): String {
        val dot = name.lastIndexOf('.')
        if (dot > 0 && dot < name.length - 1) {
            val ext = name.substring(dot + 1).lowercase()
            when (ext) {
                "apk" -> return "application/vnd.android.package-archive"
                "md", "markdown", "log", "conf", "ini", "toml", "yaml", "yml" -> return "text/plain"
            }
            val byExt = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
            if (!byExt.isNullOrBlank()) return byExt
        }
        val trimmed = fallbackMime.trim()
        return if (trimmed.isNotEmpty() && !trimmed.equals("application/octet-stream", ignoreCase = true)) {
            trimmed
        } else {
            "*/*"
        }
    }

    /**
     * Moves a received file from the app cache into Downloads/<folder> (Android 10+,
     * no storage permission needed for files we create). MediaStore renames on clashes.
     */
    private fun saveToDownloads(
        staged: File,
        name: String,
        mime: String,
        folder: String,
        fromDevice: String = "",
    ) {
        val safeMime = resolveSafeMime(name, mime)
        val openMime = resolveOpenMime(name, mime)
        if (folder.startsWith("content://")) {
            try {
                if (!staged.exists()) return
                val fileSize = staged.length()
                val treeUri = Uri.parse(folder)
                val docId = DocumentsContract.getTreeDocumentId(treeUri)
                val parentDocUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
                val docUri = DocumentsContract.createDocument(contentResolver, parentDocUri, safeMime, name)
                    ?: throw IllegalStateException("Document creation failed")
                contentResolver.openOutputStream(docUri)?.use { out ->
                    staged.inputStream().use { it.copyTo(out) }
                } ?: throw IllegalStateException("Could not open output stream")
                val label = docId.substringAfter(':', docId).ifBlank { docId }
                Log.i(TAG, "Saved $name to $label")
                showFileSavedNotification(docUri, name, openMime, fileSize, label, fromDevice)
            } catch (e: Exception) {
                Log.w(TAG, "Could not save $name", e)
                mainHandler.post {
                    Toast.makeText(this, getString(R.string.file_save_failed, name), Toast.LENGTH_LONG).show()
                }
            } finally {
                staged.delete()
            }
            return
        }
        val relRoot = Environment.DIRECTORY_DOWNLOADS.ifBlank { "Download" }.trim('/')
        val stripped = folder.trim().trim('/')
            .replace(Regex("^downloads?/", RegexOption.IGNORE_CASE), "")
            .trimStart('/')
        val sub = stripped.ifBlank { "Clipper" }
            .replace(Regex("[^\\p{L}\\p{N} ._-]"), "_")
        try {
            if (!staged.exists()) return
            val fileSize = staged.length()
            if (Build.VERSION.SDK_INT < 29) {
                saveToDownloadsLegacy(staged, name, safeMime, openMime, fileSize, relRoot, sub, fromDevice)
                return
            }
            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, name)
                put(MediaStore.MediaColumns.MIME_TYPE, safeMime)
                put(MediaStore.MediaColumns.RELATIVE_PATH, "$relRoot/$sub/")
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
            val resolver = contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException("MediaStore insert failed")
            resolver.openOutputStream(uri)?.use { out -> staged.inputStream().use { it.copyTo(out) } }
            values.clear()
            values.put(MediaStore.MediaColumns.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
            val actualRelPath = resolver.query(
                uri,
                arrayOf(MediaStore.MediaColumns.RELATIVE_PATH),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(MediaStore.MediaColumns.RELATIVE_PATH)
                    if (idx >= 0) cursor.getString(idx) else null
                } else null
            }?.trim()?.trimEnd('/')?.takeIf { it.isNotEmpty() } ?: "$relRoot/$sub"
            Log.i(TAG, "Saved $name to $actualRelPath")
            showFileSavedNotification(uri, name, openMime, fileSize, actualRelPath, fromDevice)
        } catch (e: Exception) {
            Log.w(TAG, "Could not save $name", e)
            mainHandler.post {
                Toast.makeText(this, getString(R.string.file_save_failed, name), Toast.LENGTH_LONG).show()
            }
        } finally {
            staged.delete()
        }
    }

    private fun saveToDownloadsLegacy(
        staged: File,
        name: String,
        safeMime: String,
        openMime: String,
        fileSize: Long,
        relRoot: String,
        sub: String,
        fromDevice: String,
    ) {
        if (checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED) {
            throw SecurityException("Storage permission not granted")
        }
        @Suppress("DEPRECATION")
        val targetDir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), sub)
        if (!targetDir.exists() && !targetDir.mkdirs() && !targetDir.isDirectory) {
            throw IllegalStateException("Could not create directory ${targetDir.absolutePath}")
        }
        val cleanName = name.substringAfterLast('/').substringAfterLast('\\').ifBlank { "file" }
        val dot = cleanName.lastIndexOf('.')
        val (stem, ext) = if (dot > 0 && dot < cleanName.length - 1) {
            cleanName.substring(0, dot) to cleanName.substring(dot)
        } else {
            cleanName to ""
        }
        var dest = File(targetDir, cleanName)
        var index = 1
        while (!dest.createNewFile()) {
            dest = File(targetDir, "$stem ($index)$ext")
            index++
        }
        try {
            staged.inputStream().use { input ->
                dest.outputStream().use { output ->
                    input.copyTo(output)
                }
            }
        } catch (e: Exception) {
            dest.delete()
            throw e
        }
        MediaScannerConnection.scanFile(this, arrayOf(dest.absolutePath), arrayOf(safeMime), null)
        val label = "$relRoot/$sub"
        Log.i(TAG, "Saved $name to $label")
        val uri = FileProvider.getUriForFile(this, fileProviderAuthority(this), dest)
        showFileSavedNotification(uri, name, openMime, fileSize, label, fromDevice)
    }

    private fun showFileSavedNotification(
        uri: Uri,
        name: String,
        openMime: String,
        sizeBytes: Long,
        locationLabel: String,
        fromDevice: String,
    ) {
        val nm = NotificationManagerCompat.from(this)
        if (!nm.areNotificationsEnabled()) {
            mainHandler.post {
                Toast.makeText(this, getString(R.string.file_saved, name, locationLabel), Toast.LENGTH_SHORT).show()
            }
            return
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val openIntent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, openMime)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        val openPendingIntent = PendingIntent.getActivity(
            this,
            (uri.toString() + ":open").hashCode(),
            openIntent,
            flags,
        )
        val downloadsIntent = Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val downloadsPendingIntent = PendingIntent.getActivity(
            this,
            (uri.toString() + ":downloads").hashCode(),
            downloadsIntent,
            flags,
        )
        val sizeText = android.text.format.Formatter.formatShortFileSize(this, sizeBytes)
        val subtitle = if (fromDevice.isNotBlank()) {
            getString(R.string.file_saved_subtitle, sizeText, locationLabel, fromDevice)
        } else {
            getString(R.string.file_saved_subtitle_no_peer, sizeText, locationLabel)
        }
        val notification = NotificationCompat.Builder(this, FILES_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(name)
            .setContentText(subtitle)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setAutoCancel(true)
            .setContentIntent(openPendingIntent)
            .addAction(0, getString(R.string.file_action_open), openPendingIntent)
            .addAction(0, getString(R.string.file_action_downloads), downloadsPendingIntent)
            .build()
        try {
            nm.notify(uri.toString(), FILE_SAVED_NOTIFICATION_ID, notification)
        } catch (e: SecurityException) {
            Log.w(TAG, "Cannot show file saved notification: notifications are off", e)
            mainHandler.post {
                Toast.makeText(this, getString(R.string.file_saved, name, locationLabel), Toast.LENGTH_SHORT).show()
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

    private fun defaultDownloadsRelativePath(): String {
        val root = Environment.DIRECTORY_DOWNLOADS.ifBlank { "Download" }.trim('/')
        return "$root/Clipper"
    }

    private fun shortDeviceLabel(device: String): String {
        val trimmed = device.trim()
        if (trimmed.isEmpty()) return "Clip"
        if (trimmed.startsWith("macbook", ignoreCase = true)) return "Mac"
        val token = trimmed.split(Regex("\\s+"), limit = 2).firstOrNull().orEmpty()
        if (token.isEmpty()) return "Clip"
        return if (token.length > 5) token.take(4) else token
    }

    private fun formatEta(remainingSec: Long): String {
        return if (remainingSec < 60L) {
            getString(R.string.transfer_eta_sec, remainingSec)
        } else {
            val mins = ((remainingSec + 30L) / 60L).coerceAtLeast(1L)
            getString(R.string.transfer_eta_min, mins)
        }
    }

    private fun handleTransferProgress(
        id: String,
        name: String,
        device: String,
        direction: String,
        bytes: Long,
        total: Long,
        status: String,
    ) {
        if (id.isEmpty()) return
        val tag = "$id:$device"
        val nm = getSystemService(NotificationManager::class.java)
        if (status != "active" && status != "waiting") {
            synchronized(transferNotifyLock) {
                lastTransferNotify.remove(tag)
                transferStartedAt.remove(tag)
            }
            nm.cancel(tag, TRANSFER_NOTIFICATION_ID)
            return
        }
        val useLiveUpdate = Build.VERSION.SDK_INT >= 36 && liveIslandEnabled
        val now = SystemClock.elapsedRealtime()
        val isFirst: Boolean
        val startedAt: Long?
        synchronized(transferNotifyLock) {
            val prev = lastTransferNotify[tag]
            if (!useLiveUpdate && status == "active" && total in 1 until TRANSFER_NOTIFY_MIN_BYTES && prev == null) {
                return
            }
            val throttleMs = if (useLiveUpdate) 350L else 500L
            if (prev != null && prev.second == status && now - prev.first < throttleMs) {
                return
            }
            isFirst = prev == null
            lastTransferNotify[tag] = now to status
            startedAt = if (status == "active") {
                transferStartedAt.getOrPut(tag) { now }
            } else {
                null
            }
        }

        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val openApp = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), flags)
        val cancelIntent = PendingIntent.getService(
            this,
            tag.hashCode(),
            Intent(this, ClipperSyncService::class.java)
                .setAction(ACTION_CANCEL_TRANSFER)
                .putExtra(EXTRA_TRANSFER_ID, id)
                .putExtra(EXTRA_TRANSFER_TAG, tag),
            flags,
        )
        val smallIcon = if (direction == "send") R.drawable.ic_stat_upload else R.drawable.ic_stat_download
        val subText = if (direction == "send") {
            getString(R.string.transfer_sub_sending, device)
        } else {
            getString(R.string.transfer_sub_receiving, device)
        }
        val pct = if (total > 0) ((bytes * 100L) / total).toInt().coerceIn(0, 100) else 0
        val etaText = if (status == "active" && startedAt != null && bytes > 0 && total > bytes) {
            val elapsedMs = now - startedAt
            if (elapsedMs >= 1000L) {
                val remainingMs = ((total - bytes).toDouble() / bytes.toDouble()) * elapsedMs.toDouble()
                val remainingSec = ((remainingMs + 500.0) / 1000.0).toLong().coerceAtLeast(1L)
                formatEta(remainingSec)
            } else {
                null
            }
        } else {
            null
        }
        val text = if (status == "waiting") {
            getString(R.string.transfer_waiting, device)
        } else {
            val doneText = android.text.format.Formatter.formatShortFileSize(this, bytes)
            val totalText = android.text.format.Formatter.formatShortFileSize(this, total)
            if (etaText != null) {
                getString(R.string.transfer_progress_eta, doneText, totalText, etaText)
            } else {
                getString(R.string.transfer_progress_simple, doneText, totalText, pct)
            }
        }
        val notification = if (Build.VERSION.SDK_INT >= 36 && useLiveUpdate) {
            val indeterminate = status == "waiting" || total <= 0
            val shortDev = shortDeviceLabel(device)
            val style = Notification.ProgressStyle()
                .addProgressSegment(
                    Notification.ProgressStyle.Segment(100)
                        .setColor(if (status == "waiting") 0xFFF97316.toInt() else 0xFF14B8A6.toInt()),
                )
                .setProgress(pct)
                .setProgressIndeterminate(indeterminate)
                .setStyledByProgress(true)
            val built = Notification.Builder(this, TRANSFER_LIVE_CHANNEL_ID)
                .setSmallIcon(smallIcon)
                .setSubText(subText)
                .setContentTitle(name)
                .setContentText(text)
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .setCategory(Notification.CATEGORY_PROGRESS)
                .setColorized(false)
                .setShortCriticalText(if (status == "waiting") "$shortDev · …" else "$shortDev · $pct%")
                .setStyle(style)
                .addExtras(android.os.Bundle().apply { putBoolean("android.requestPromotedOngoing", true) })
                .setContentIntent(openApp)
                .addAction(Notification.Action.Builder(null, getString(R.string.transfer_cancel), cancelIntent).build())
                .build()
            if (isFirst) {
                Log.i(
                    TAG,
                    "Live update transfer: promotable=${built.hasPromotableCharacteristics()} canPost=${nm.canPostPromotedNotifications()}",
                )
            }
            built
        } else {
            NotificationCompat.Builder(this, TRANSFER_CHANNEL_ID)
                .setSmallIcon(smallIcon)
                .setSubText(subText)
                .setContentTitle(name)
                .setContentText(text)
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .setPriority(NotificationCompat.PRIORITY_LOW)
                .setProgress(100, pct, status == "waiting" || total <= 0)
                .setContentIntent(openApp)
                .addAction(0, getString(R.string.transfer_cancel), cancelIntent)
                .build()
        }
        try {
            nm.notify(tag, TRANSFER_NOTIFICATION_ID, notification)
        } catch (e: SecurityException) {
            Log.w(TAG, "Cannot show transfer progress: notifications are off", e)
        }
    }

    /** Asks whether to accept a large incoming file (Accept / Decline). */
    private fun showOffer(id: String, name: String, size: Long, from: String) {
        if (id.isEmpty()) return
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        fun reply(accept: Boolean) = PendingIntent.getService(
            this,
            (id + accept).hashCode(),
            Intent(this, ClipperSyncService::class.java).setAction(ACTION_OFFER_REPLY)
                .putExtra(EXTRA_OFFER_ID, id).putExtra(EXTRA_ACCEPT, accept),
            flags,
        )
        val sizeText = android.text.format.Formatter.formatShortFileSize(this, size)
        val notification = NotificationCompat.Builder(this, FILES_CHANNEL_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(getString(R.string.offer_title))
            .setContentText(getString(R.string.offer_text, name, sizeText, from))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(false)
            .addAction(0, getString(R.string.offer_accept), reply(true))
            .addAction(0, getString(R.string.offer_decline), reply(false))
            .build()
        try {
            getSystemService(NotificationManager::class.java).notify(id, OFFER_NOTIFICATION_ID, notification)
        } catch (e: SecurityException) {
            Log.w(TAG, "Cannot show the file offer: notifications are off", e)
        }
    }

    /** Shows a heads-up notification when another device asks to pair while the UI isn't ready. */
    private fun showPairingRequestNotification(sessionId: String, deviceName: String) {
        if (sessionId.isEmpty()) return
        val nm = NotificationManagerCompat.from(this)
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val openIntent = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val openPendingIntent = PendingIntent.getActivity(
            this,
            sessionId.hashCode(),
            openIntent,
            flags,
        )
        val displayName = deviceName.ifBlank { getString(R.string.pairing_unknown_device) }
        val notification = NotificationCompat.Builder(this, PAIRING_CHANNEL_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(getString(R.string.pairing_request_title))
            .setContentText(getString(R.string.pairing_request_text, displayName))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_EVENT)
            .setAutoCancel(true)
            .setTimeoutAfter(90_000L)
            .setContentIntent(openPendingIntent)
            .build()
        try {
            nm.notify(sessionId, PAIRING_NOTIFICATION_ID, notification)
        } catch (e: SecurityException) {
            Log.w(TAG, "Cannot show pairing request notification: notifications are off", e)
        }
    }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(FILES_CHANNEL_ID, getString(R.string.files_channel), NotificationManager.IMPORTANCE_HIGH),
        )
        nm.createNotificationChannel(
            NotificationChannel(PAIRING_CHANNEL_ID, getString(R.string.pairing_channel), NotificationManager.IMPORTANCE_HIGH),
        )
        val transferChannel = NotificationChannel(
            TRANSFER_CHANNEL_ID,
            getString(R.string.transfer_channel),
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            setShowBadge(false)
        }
        nm.createNotificationChannel(transferChannel)
        if (Build.VERSION.SDK_INT >= 36) {
            val liveChannel = NotificationChannel(
                TRANSFER_LIVE_CHANNEL_ID,
                getString(R.string.transfer_live_channel),
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                setSound(null, null)
                enableVibration(false)
                setShowBadge(false)
            }
            nm.createNotificationChannel(liveChannel)
        }
        val channel = NotificationChannel(CHANNEL_ID, "Clipboard sync", NotificationManager.IMPORTANCE_LOW).apply {
            description = "Keeps clipboard sync running in the background"
            setShowBadge(false)
        }
        nm.createNotificationChannel(channel)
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
