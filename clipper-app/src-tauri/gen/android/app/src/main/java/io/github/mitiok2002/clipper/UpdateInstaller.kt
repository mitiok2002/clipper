package io.github.mitiok2002.clipper

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import javax.net.ssl.HttpsURLConnection

/**
 * Fetches Android update manifests, downloads & verifies release APKs over HTTPS,
 * and launches the system package installer via FileProvider.
 */
object UpdateInstaller {
    private const val TAG = "ClipperUpdate"
    private const val USER_AGENT = "Clipper-Android"
    private const val MAX_REDIRECTS = 5
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val MANIFEST_READ_TIMEOUT_MS = 15_000
    private const val APK_READ_TIMEOUT_MS = 30_000
    private const val MAX_MANIFEST_BYTES = 1024 * 1024 // 1 MiB
    private const val MAX_APK_BYTES = 200L * 1024L * 1024L // 200 MiB
    private const val PROGRESS_INTERVAL_MS = 200L
    private const val UPDATES_DIR = "updates"
    private const val APK_FILENAME = "clipper-update.apk"
    private const val PART_FILENAME = "clipper-update.apk.part"

    data class InstallResult(
        val started: Boolean,
        val needsInstallPermission: Boolean,
        val message: String? = null,
    )

    fun cleanupStaleUpdates(context: Context) {
        try {
            val dir = File(context.cacheDir, UPDATES_DIR)
            if (!dir.exists()) return
            dir.listFiles()?.forEach { file ->
                if (!file.delete()) {
                    Log.w(TAG, "Failed to delete stale update file: ${file.name}")
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "Failed to clean up stale updates", e)
        }
    }

    fun fetchManifest(url: String): String {
        val conn = openHttpsConnection(
            initialUrl = url,
            readTimeoutMs = MANIFEST_READ_TIMEOUT_MS,
            accept = "application/json",
        )
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                throw IOException("Update check failed with HTTP $code")
            }
            val contentLength = conn.contentLengthLong
            if (contentLength > MAX_MANIFEST_BYTES) {
                throw IOException("Update manifest exceeds size limit")
            }
            conn.inputStream.use { input ->
                val buffer = ByteArray(8192)
                val out = ByteArrayOutputStream()
                var total = 0
                while (true) {
                    val read = input.read(buffer)
                    if (read == -1) break
                    total += read
                    if (total > MAX_MANIFEST_BYTES) {
                        throw IOException("Update manifest exceeds 1 MiB cap")
                    }
                    out.write(buffer, 0, read)
                }
                return out.toString(Charsets.UTF_8.name())
            }
        } finally {
            conn.disconnect()
        }
    }

    fun downloadAndInstall(
        context: Context,
        url: String,
        expectedSha256: String,
        version: String,
        onProgress: (phase: String, downloadedBytes: Long, totalBytes: Long?) -> Unit,
    ): InstallResult {
        val expectedHex = expectedSha256.trim().lowercase()
        require(expectedHex.length == 64 && expectedHex.all { it in '0'..'9' || it in 'a'..'f' }) {
            "Invalid expected SHA-256 digest"
        }

        val updatesDir = File(context.cacheDir, UPDATES_DIR).apply { mkdirs() }
        val apkFile = File(updatesDir, APK_FILENAME)
        val partFile = File(updatesDir, PART_FILENAME)

        val cachedMatches = apkFile.exists() && runCatching { sha256Hex(apkFile) == expectedHex }.getOrDefault(false)
        if (cachedMatches) {
            Log.i(TAG, "Reusing verified cached APK for v$version")
        } else {
            apkFile.delete()
            partFile.delete()
            downloadAndVerifyApk(url, expectedHex, partFile, apkFile, onProgress)
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !context.packageManager.canRequestPackageInstalls()) {
            Log.i(TAG, "Missing REQUEST_INSTALL_PACKAGES permission; opening settings")
            val settingsIntent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:${context.packageName}"),
            ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(settingsIntent)
            return InstallResult(
                started = false,
                needsInstallPermission = true,
                message = "Allow installing unknown apps for Clipper, then tap Install again.",
            )
        }

        val apkSize = apkFile.length().takeIf { it > 0 }
        onProgress("installing", apkSize ?: 0L, apkSize)

        val apkUri = FileProvider.getUriForFile(
            context,
            ClipperSyncService.fileProviderAuthority(context),
            apkFile,
        )
        val installIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(apkUri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(installIntent)
        return InstallResult(started = true, needsInstallPermission = false, message = null)
    }

    private fun downloadAndVerifyApk(
        url: String,
        expectedHex: String,
        partFile: File,
        apkFile: File,
        onProgress: (phase: String, downloadedBytes: Long, totalBytes: Long?) -> Unit,
    ) {
        val conn = openHttpsConnection(
            initialUrl = url,
            readTimeoutMs = APK_READ_TIMEOUT_MS,
            accept = "application/octet-stream",
        )
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                throw IOException("APK download failed with HTTP $code")
            }
            val totalBytes = conn.contentLengthLong.takeIf { it > 0 }
            if (totalBytes != null && totalBytes > MAX_APK_BYTES) {
                throw IOException("APK size ($totalBytes bytes) exceeds 200 MiB limit")
            }

            onProgress("downloading", 0L, totalBytes)
            val digest = MessageDigest.getInstance("SHA-256")
            var downloaded = 0L
            var lastEmitAt = SystemClock.elapsedRealtime()

            try {
                conn.inputStream.use { input ->
                    FileOutputStream(partFile).use { output ->
                        val buffer = ByteArray(16 * 1024)
                        while (true) {
                            val read = input.read(buffer)
                            if (read == -1) break
                            downloaded += read
                            if (downloaded > MAX_APK_BYTES) {
                                throw IOException("APK download exceeds 200 MiB limit")
                            }
                            output.write(buffer, 0, read)
                            digest.update(buffer, 0, read)

                            val now = SystemClock.elapsedRealtime()
                            if (now - lastEmitAt >= PROGRESS_INTERVAL_MS) {
                                lastEmitAt = now
                                onProgress("downloading", downloaded, totalBytes)
                            }
                        }
                        output.flush()
                    }
                }
            } catch (e: Exception) {
                partFile.delete()
                throw e
            }

            onProgress("verifying", downloaded, totalBytes ?: downloaded)
            val actualHex = digest.digest().joinToString("") { "%02x".format(it) }
            if (actualHex != expectedHex) {
                partFile.delete()
                throw IOException("Downloaded APK checksum mismatch")
            }

            if (apkFile.exists() && !apkFile.delete()) {
                partFile.delete()
                throw IOException("Could not replace previous cached APK")
            }
            if (!partFile.renameTo(apkFile)) {
                partFile.delete()
                throw IOException("Could not finalize downloaded APK")
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun openHttpsConnection(
        initialUrl: String,
        readTimeoutMs: Int,
        accept: String,
    ): HttpsURLConnection {
        var currentUrl = URL(initialUrl)
        for (redirectCount in 0..MAX_REDIRECTS) {
            if (!currentUrl.protocol.equals("https", ignoreCase = true)) {
                throw IOException("Refusing non-HTTPS update URL: $currentUrl")
            }
            val conn = (currentUrl.openConnection() as? HttpsURLConnection)
                ?: throw IOException("Expected HTTPS connection for $currentUrl")
            conn.instanceFollowRedirects = false
            conn.connectTimeout = CONNECT_TIMEOUT_MS
            conn.readTimeout = readTimeoutMs
            conn.setRequestProperty("User-Agent", USER_AGENT)
            conn.setRequestProperty("Accept", accept)
            conn.connect()

            val code = conn.responseCode
            if (code in listOf(
                    HttpURLConnection.HTTP_MOVED_PERM,
                    HttpURLConnection.HTTP_MOVED_TEMP,
                    HttpURLConnection.HTTP_SEE_OTHER,
                    307,
                    308,
                )
            ) {
                val location = conn.getHeaderField("Location")
                conn.disconnect()
                if (location.isNullOrBlank()) {
                    throw IOException("Redirect response ($code) missing Location header")
                }
                if (redirectCount == MAX_REDIRECTS) {
                    throw IOException("Too many redirects while fetching update")
                }
                currentUrl = URL(currentUrl, location)
                continue
            }
            return conn
        }
        throw IOException("Too many redirects while fetching update")
    }

    private fun sha256Hex(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        FileInputStream(file).use { input ->
            val buffer = ByteArray(16 * 1024)
            while (true) {
                val read = input.read(buffer)
                if (read == -1) break
                digest.update(buffer, 0, read)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}
