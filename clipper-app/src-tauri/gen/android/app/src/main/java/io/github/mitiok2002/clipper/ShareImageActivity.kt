package io.github.mitiok2002.clipper

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.widget.Toast

/**
 * Share target for images (screenshot preview "Share", Gallery, browsers): sends the
 * image to paired devices' clipboards without opening the app UI, then closes.
 */
class ShareImageActivity : Activity() {

    companion object {
        private const val TAG = "ClipperShare"
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        overridePendingTransition(0, 0)

        val uri = sharedUri(intent)
        if (uri == null) {
            finishQuietly()
            return
        }
        if (!ClipperSyncService.isConnected()) {
            // The Rust core runs only after the app has been opened and unlocked.
            Toast.makeText(this, R.string.share_open_app, Toast.LENGTH_LONG).show()
            startActivity(
                Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            finishQuietly()
            return
        }

        // The read permission for the URI belongs to this activity: read before finishing.
        Thread {
            val bytes = ClipImages.read(this, uri)
            val sent = bytes != null && ClipperSyncService.submitSharedImage(bytes)
            Log.i(TAG, "Shared image ${if (sent) "sent" else "not sent"} (${bytes?.size ?: 0} bytes)")
            runOnUiThread {
                val message = when {
                    bytes == null -> R.string.share_unreadable
                    sent -> R.string.share_sent
                    else -> R.string.share_open_app
                }
                Toast.makeText(applicationContext, message, Toast.LENGTH_SHORT).show()
                finishQuietly()
            }
        }.start()
    }

    private fun sharedUri(intent: Intent?): Uri? {
        if (intent == null) return null
        val stream: Uri? = when (intent.action) {
            Intent.ACTION_SEND -> if (Build.VERSION.SDK_INT >= 33) {
                intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
            } else {
                @Suppress("DEPRECATION")
                intent.getParcelableExtra(Intent.EXTRA_STREAM)
            }
            else -> null
        }
        return stream ?: intent.clipData?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.uri
    }

    private fun finishQuietly() {
        finish()
        overridePendingTransition(0, 0)
    }
}
