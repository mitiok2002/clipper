package io.github.mitiok2002.clipper

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.WindowManager

/**
 * Invisible activity that briefly takes focus so the clipboard can be read
 * (Android 10+ only lets the focused app or the default keyboard read it),
 * hands the text to [ClipperSyncService] and closes.
 *
 * The window is 1x1 px and never takes touches, so even if a vendor ROM
 * delays focus it cannot block the screen; it gives up after [FOCUS_TIMEOUT_MS].
 */
class ClipboardReadActivity : Activity() {

    companion object {
        private const val TAG = "ClipperRead"
        private const val FOCUS_TIMEOUT_MS = 1500L

        fun intent(context: Context): Intent =
            Intent(context, ClipboardReadActivity::class.java).addFlags(
                Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_NO_ANIMATION or
                    Intent.FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS,
            )

        fun readNow(context: Context) {
            val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            val clip = clipboard.primaryClip?.takeIf { it.itemCount > 0 } ?: return
            val item = clip.getItemAt(0)
            val uri = item.uri
            if (uri != null && isImage(context, clip, uri)) {
                // Read off the main thread; the activity can close right away.
                val appContext = context.applicationContext
                Thread { ClipImages.read(appContext, uri)?.let(ClipperSyncService::submitImage) }.start()
            } else if (uri == null || item.text != null) {
                val text = item.coerceToText(context)?.toString()
                if (!text.isNullOrEmpty()) ClipperSyncService.submitCopy(text)
            }
        }

        private fun isImage(context: Context, clip: ClipData, uri: Uri): Boolean {
            // Our own clipboard image (received from a peer): never send it back.
            if (uri.authority == ClipperSyncService.fileProviderAuthority(context)) return false
            if (clip.description.hasMimeType("image/*")) return true
            return context.contentResolver.getType(uri)?.startsWith("image/") == true
        }
    }

    private val handler = Handler(Looper.getMainLooper())
    private var done = false
    private var startedAt = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        startedAt = System.currentTimeMillis()
        window.apply {
            setGravity(Gravity.START or Gravity.TOP)
            attributes = attributes.apply {
                width = 1
                height = 1
                x = 0
                y = 0
                dimAmount = 0f
            }
            addFlags(
                WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            )
        }
        overridePendingTransition(0, 0)
        handler.postDelayed({
            if (!done) {
                Log.w(TAG, "No window focus after ${FOCUS_TIMEOUT_MS}ms, giving up")
                close()
            }
        }, FOCUS_TIMEOUT_MS)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || done) return
        Log.i(TAG, "Read clipboard ${System.currentTimeMillis() - startedAt}ms after start")
        readNow(this)
        close()
    }

    private fun close() {
        done = true
        handler.removeCallbacksAndMessages(null)
        finish()
        overridePendingTransition(0, 0)
    }
}
