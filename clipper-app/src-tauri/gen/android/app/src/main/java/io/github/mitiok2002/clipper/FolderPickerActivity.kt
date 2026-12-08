package io.github.mitiok2002.clipper

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.Log

/**
 * Invisible activity that opens Android's folder picker (SAF document tree)
 * and reports the persisted tree URI (or null on cancel) back to [ClipperSyncService].
 */
class FolderPickerActivity : Activity() {

    companion object {
        private const val TAG = "ClipperFolder"
        private const val REQUEST = 4712

        fun start(context: Context): Boolean = try {
            context.startActivity(
                Intent(context, FolderPickerActivity::class.java).addFlags(
                    Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION,
                ),
            )
            true
        } catch (e: Exception) {
            Log.w(TAG, "Could not open folder picker", e)
            false
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        overridePendingTransition(0, 0)
        if (savedInstanceState == null) {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
                addFlags(
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or
                        Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                        Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or
                        Intent.FLAG_GRANT_PREFIX_URI_PERMISSION,
                )
            }
            try {
                @Suppress("DEPRECATION")
                startActivityForResult(intent, REQUEST)
            } catch (e: Exception) {
                Log.w(TAG, "Could not start document tree picker", e)
                ClipperSyncService.onFolderPicked(null)
                finish()
                overridePendingTransition(0, 0)
            }
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQUEST) return
        val uri = if (resultCode == RESULT_OK) data?.data else null
        if (uri != null) {
            try {
                contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
                )
            } catch (e: Exception) {
                Log.w(TAG, "Could not persist URI permission for $uri", e)
            }
            ClipperSyncService.onFolderPicked(uri.toString())
        } else {
            ClipperSyncService.onFolderPicked(null)
        }
        finish()
        overridePendingTransition(0, 0)
    }
}
