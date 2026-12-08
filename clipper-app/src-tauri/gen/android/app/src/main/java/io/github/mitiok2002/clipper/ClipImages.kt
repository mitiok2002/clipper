package io.github.mitiok2002.clipper

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Log
import java.io.ByteArrayOutputStream

/** Reads images shared with or copied into Clipper, in a form the Rust core accepts. */
object ClipImages {
    private const val TAG = "ClipperImages"

    /** Matches MAX_IMAGE_BYTES in the Rust core. */
    const val MAX_IMAGE_BYTES = 12 * 1024 * 1024

    /**
     * PNG/JPEG bytes as they are; other formats (HEIC, WebP...) re-encoded as PNG.
     * Null if unreadable or too large. Blocking: call off the main thread.
     */
    fun read(context: Context, uri: Uri): ByteArray? {
        try {
            val out = ByteArrayOutputStream()
            val input = context.contentResolver.openInputStream(uri) ?: return null
            input.use {
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = it.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    // Leave room for formats that shrink when re-encoded.
                    if (out.size() > MAX_IMAGE_BYTES * 2) return null
                }
            }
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
            Log.i(TAG, "Read image: ${encoded.size} bytes")
            return encoded
        } catch (e: Exception) {
            Log.w(TAG, "Could not read image", e)
            return null
        }
    }
}
