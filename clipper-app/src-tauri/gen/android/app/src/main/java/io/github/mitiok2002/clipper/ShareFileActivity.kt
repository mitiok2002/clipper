package io.github.mitiok2002.clipper

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.view.ContextThemeWrapper
import java.io.File
import java.util.UUID

/**
 * Share target for any file: sends it to paired computers, where it is saved
 * as a file (Desktop by default). Works without opening the app UI.
 */
class ShareFileActivity : Activity() {

    companion object {
        private const val TAG = "ClipperShareFile"
    }

    private var pickerDialog: AlertDialog? = null
    private var sendStarted = false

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

        val onlinePeers = ClipperSyncService.getOnlinePeers()
        if (onlinePeers.isEmpty()) {
            Toast.makeText(this, R.string.share_file_no_online, Toast.LENGTH_SHORT).show()
            finishQuietly()
            return
        }
        if (onlinePeers.size == 1) {
            sendUris(uris, listOf(onlinePeers[0].peerId))
            return
        }

        val names = onlinePeers.map { it.deviceName }.toTypedArray<CharSequence>()
        val checked = BooleanArray(onlinePeers.size) { true }
        val themedContext = ContextThemeWrapper(this, R.style.Theme_clipper_app)
        lateinit var dialog: AlertDialog
        dialog = AlertDialog.Builder(themedContext)
            .setTitle(R.string.share_choose_devices_title)
            .setMultiChoiceItems(names, checked) { _, which, isChecked ->
                checked[which] = isChecked
                dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.isEnabled = checked.any { it }
            }
            .setPositiveButton(R.string.share_choose_devices_send) { d, _ ->
                if (sendStarted) return@setPositiveButton
                val selectedIds = onlinePeers.indices
                    .filter { checked[it] }
                    .map { onlinePeers[it].peerId }
                if (selectedIds.isEmpty()) {
                    finishQuietly()
                    return@setPositiveButton
                }
                sendStarted = true
                pickerDialog = null
                d.dismiss()
                sendUris(uris, selectedIds)
            }
            .setNegativeButton(android.R.string.cancel) { _, _ ->
                pickerDialog = null
                finishQuietly()
            }
            .setOnCancelListener {
                pickerDialog = null
                finishQuietly()
            }
            .create()
        pickerDialog = dialog
        dialog.show()
    }

    override fun onDestroy() {
        pickerDialog?.dismiss()
        pickerDialog = null
        super.onDestroy()
    }

    private fun sendUris(uris: List<Uri>, peerIds: List<String>) {
        // Read while this activity still holds the read grant for the URIs.
        Thread {
            var sent = 0
            var failed = 0
            for (uri in uris) {
                val name = displayName(uri)
                val copy = copyToCache(uri)
                when {
                    copy == null -> failed++
                    ClipperSyncService.submitPath(
                        copy.absolutePath,
                        name,
                        contentResolver.getType(uri),
                        peerIds,
                    ) -> sent++
                    else -> {
                        copy.delete()
                        failed++
                    }
                }
            }
            Log.i(TAG, "Shared ${uris.size} file(s) to ${peerIds.size} device(s): $sent sent, $failed unreadable")
            runOnUiThread {
                val text = when {
                    sent > 0 && failed == 0 -> resources.getQuantityString(R.plurals.share_files_sent, sent, sent)
                    sent > 0 -> getString(R.string.share_files_partly, sent, failed)
                    else -> getString(R.string.share_file_unreadable)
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

    /**
     * Copies the shared file into the app cache, where the core can read it after this
     * activity (and its read grant) is gone. Null if it cannot be read.
     */
    private fun copyToCache(uri: Uri): File? {
        val dir = File(cacheDir, "outgoing").apply { mkdirs() }
        val file = File(dir, UUID.randomUUID().toString())
        return try {
            val input = contentResolver.openInputStream(uri) ?: return null
            input.use { inp -> file.outputStream().use { out -> inp.copyTo(out, 256 * 1024) } }
            file
        } catch (e: Exception) {
            Log.w(TAG, "Could not read $uri", e)
            file.delete()
            null
        }
    }

    private fun finishQuietly() {
        finish()
        overridePendingTransition(0, 0)
    }
}
