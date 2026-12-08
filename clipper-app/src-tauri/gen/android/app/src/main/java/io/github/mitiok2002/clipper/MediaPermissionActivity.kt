package io.github.mitiok2002.clipper

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.Log

/**
 * Invisible activity that asks for photo access (needed to send new screenshots)
 * and reports back to [ClipperSyncService]. Kept apart from the Tauri activity so
 * its own permission handling cannot swallow the request.
 */
class MediaPermissionActivity : Activity() {

    companion object {
        private const val TAG = "ClipperPerm"
        private const val REQUEST = 4711

        fun start(context: Context): Boolean = try {
            context.startActivity(
                Intent(context, MediaPermissionActivity::class.java).addFlags(
                    Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION,
                ),
            )
            true
        } catch (e: Exception) {
            Log.w(TAG, "Could not ask for photo access", e)
            false
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        overridePendingTransition(0, 0)
        if (ScreenshotWatcher.hasPermission(this)) {
            done()
            return
        }
        if (savedInstanceState == null) {
            Log.i(TAG, "Asking for ${ScreenshotWatcher.permission()}")
            requestPermissions(arrayOf(ScreenshotWatcher.permission()), REQUEST)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        Log.i(TAG, "Photo access granted: ${ScreenshotWatcher.hasPermission(this)}")
        done()
    }

    private fun done() {
        ClipperSyncService.onMediaPermissionChanged()
        finish()
        overridePendingTransition(0, 0)
    }
}
