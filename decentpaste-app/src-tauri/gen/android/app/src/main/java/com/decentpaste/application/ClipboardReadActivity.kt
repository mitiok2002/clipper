package com.decentpaste.application

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.WindowManager
import java.io.ByteArrayOutputStream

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
        /** Matches MAX_IMAGE_BYTES in the Rust core. */
        private const val MAX_IMAGE_BYTES = 12 * 1024 * 1024

        fun intent(context: Context): Intent =
            Intent(context, ClipboardReadActivity::class.java).addFlags(
                Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_NO_ANIMATION or
                    Intent.FLAG_ACTIVITY_EXCLUDE_FROM_RECENTS,
            )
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
        val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val clip = clipboard.primaryClip?.takeIf { it.itemCount > 0 }
        Log.i(TAG, "Read clipboard ${System.currentTimeMillis() - startedAt}ms after start")
        if (clip != null) {
            val item = clip.getItemAt(0)
            val uri = item.uri
            if (uri != null && isImage(clip, uri)) {
                // Read off the main thread; the activity can close right away.
                val appContext = applicationContext
                Thread { readImage(appContext, uri)?.let(ClipperSyncService::submitImage) }.start()
            } else if (uri == null || item.text != null) {
                val text = item.coerceToText(this)?.toString()
                if (!text.isNullOrEmpty()) ClipperSyncService.submitCopy(text)
            }
        }
        close()
    }

    private fun isImage(clip: ClipData, uri: Uri): Boolean {
        // Our own clipboard image (received from a peer): never send it back.
        if (uri.authority == ClipperSyncService.fileProviderAuthority(this)) return false
        if (clip.description.hasMimeType("image/*")) return true
        return contentResolver.getType(uri)?.startsWith("image/") == true
    }

    /** PNG/JPEG bytes as they are; other formats (HEIC, WebP...) re-encoded as PNG. */
    private fun readImage(context: Context, uri: Uri): ByteArray? {
        try {
            val out = ByteArrayOutputStream()
            context.contentResolver.openInputStream(uri)?.use { input ->
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    if (out.size() > MAX_IMAGE_BYTES * 2) return null
                }
            } ?: return null
            val bytes = out.toByteArray()
            val isPng = bytes.size > 8 && bytes[0] == 0x89.toByte() && bytes[1] == 'P'.code.toByte()
            val isJpeg = bytes.size > 2 && bytes[0] == 0xFF.toByte() && bytes[1] == 0xD8.toByte()
            val encoded = if (isPng || isJpeg) {
                bytes
            } else {
                val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return null
                ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
                    .toByteArray()
            }
            if (encoded.size > MAX_IMAGE_BYTES) {
                Log.w(TAG, "Image too large to sync: ${encoded.size} bytes")
                return null
            }
            Log.i(TAG, "Read clipboard image: ${encoded.size} bytes")
            return encoded
        } catch (e: Exception) {
            Log.w(TAG, "Could not read clipboard image", e)
            return null
        }
    }

    private fun close() {
        done = true
        handler.removeCallbacksAndMessages(null)
        finish()
        overridePendingTransition(0, 0)
    }
}
