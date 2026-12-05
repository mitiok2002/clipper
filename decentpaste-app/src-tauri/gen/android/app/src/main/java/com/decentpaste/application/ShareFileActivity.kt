package com.decentpaste.application

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * Share target for any file: sends it to paired computers, where it is saved
 * as a file (Desktop by default). Works without opening the app UI.
 */
class ShareFileActivity : Activity() {

    companion object {
        private const val TAG = "ClipperShareFile"
        /** Matches MAX_FILE_BYTES in the Rust core. */
        private const val MAX_FILE_BYTES = 16 * 1024 * 1024
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        overridePendingTransition(0, 0)

        val uris = sharedUris(intent)
        if (uris.isEmpty()) {
            Toast.makeText(this, R.string.share_file_nothing, Toast.LENGTH_SHORT).show()
            finishQuietly()
            return
        }
        if (!ClipperSyncService.isConnected()) {
            Toast.makeText(this, R.string.share_open_app, Toast.LENGTH_LONG).show()
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            finishQuietly()
            return
        }

        // Read while this activity still holds the read grant for the URIs.
        Thread {
            var sent = 0
            var tooLarge = 0
            for (uri in uris) {
                val name = displayName(uri)
                val bytes = readLimited(uri)
                when {
                    bytes == null -> tooLarge++
                    ClipperSyncService.submitFile(name, contentResolver.getType(uri), bytes) -> sent++
                }
            }
            Log.i(TAG, "Shared ${uris.size} file(s): $sent sent, $tooLarge too large or unreadable")
            runOnUiThread {
                val text = when {
                    sent > 0 && tooLarge == 0 -> resources.getQuantityString(R.plurals.share_files_sent, sent, sent)
                    sent > 0 -> getString(R.string.share_files_partly, sent, tooLarge)
                    else -> getString(R.string.share_file_too_large)
                }
                Toast.makeText(applicationContext, text, Toast.LENGTH_SHORT).show()
                finishQuietly()
            }
        }.start()
    }

    private fun sharedUris(intent: Intent?): List<Uri> {
        if (intent == null) return emptyList()
        val uris = ArrayList<Uri>()
        when (intent.action) {
            Intent.ACTION_SEND -> {
                val uri: Uri? = if (Build.VERSION.SDK_INT >= 33) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(Intent.EXTRA_STREAM)
                }
                uri?.let(uris::add)
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val list: List<Uri>? = if (Build.VERSION.SDK_INT >= 33) {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                }
                list?.let(uris::addAll)
            }
        }
        if (uris.isEmpty()) {
            intent.clipData?.let { clip ->
                for (i in 0 until clip.itemCount) clip.getItemAt(i).uri?.let(uris::add)
            }
        }
        return uris
    }

    private fun displayName(uri: Uri): String {
        try {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0)?.takeIf { it.isNotBlank() }?.let { return it }
            }
        } catch (_: Exception) {
        }
        return uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "file"
    }

    /** The file's bytes, or null if unreadable or over the limit. */
    private fun readLimited(uri: Uri): ByteArray? = try {
        contentResolver.openInputStream(uri)?.use { input ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(64 * 1024)
            var tooLarge = false
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                out.write(buf, 0, n)
                if (out.size() > MAX_FILE_BYTES) {
                    tooLarge = true
                    break
                }
            }
            if (tooLarge) null else out.toByteArray()
        }
    } catch (e: Exception) {
        Log.w(TAG, "Could not read $uri", e)
        null
    }

    private fun finishQuietly() {
        finish()
        overridePendingTransition(0, 0)
    }
}
