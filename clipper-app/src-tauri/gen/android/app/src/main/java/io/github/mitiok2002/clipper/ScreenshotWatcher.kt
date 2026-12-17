package io.github.mitiok2002.clipper

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.HandlerThread
import android.provider.MediaStore
import android.util.Log
import java.io.File

/**
 * Watches one photo folder (a MediaStore relative path such as "Pictures/Screenshots/")
 * and hands every image added after [start] to [onNew]. Older images are never sent.
 */
class ScreenshotWatcher(
    private val context: Context,
    val folder: String,
    private val onNew: (name: String, bytes: ByteArray) -> Unit,
) {
    companion object {
        private const val TAG = "ClipperShots"
        /** Screenshot tools insert the row first and finish writing a moment later. */
        private const val SETTLE_MS = 700L

        fun permission(): String =
            if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES
            else Manifest.permission.READ_EXTERNAL_STORAGE

        fun hasPermission(context: Context): Boolean =
            context.checkSelfPermission(permission()) == PackageManager.PERMISSION_GRANTED

        /** Photo folders, most images first (for picking the screenshot folder). */
        fun listFolders(context: Context): List<String> {
            if (Build.VERSION.SDK_INT < 29) {
                if (!hasPermission(context)) return emptyList()
                @Suppress("DEPRECATION")
                val rootPrefix = Environment.getExternalStorageDirectory().absolutePath.trimEnd('/') + "/"
                val counts = HashMap<String, Int>()
                try {
                    @Suppress("DEPRECATION")
                    val dataCol = MediaStore.MediaColumns.DATA
                    context.contentResolver.query(
                        MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                        arrayOf(dataCol),
                        null, null, null,
                    )?.use { c ->
                        while (c.moveToNext()) {
                            val fullPath = c.getString(0) ?: continue
                            if (!fullPath.startsWith(rootPrefix)) continue
                            val rel = fullPath.removePrefix(rootPrefix)
                            val slash = rel.lastIndexOf('/')
                            if (slash <= 0) continue
                            val dir = rel.substring(0, slash + 1)
                            counts[dir] = (counts[dir] ?: 0) + 1
                        }
                    }
                } catch (e: SecurityException) {
                    Log.w(TAG, "Missing storage permission while listing photo folders", e)
                    return emptyList()
                }
                return counts.entries.sortedByDescending { it.value }.take(40).map { it.key }
            }
            val counts = HashMap<String, Int>()
            context.contentResolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                arrayOf(MediaStore.MediaColumns.RELATIVE_PATH),
                null, null, null,
            )?.use { c ->
                while (c.moveToNext()) {
                    val path = c.getString(0) ?: continue
                    counts[path] = (counts[path] ?: 0) + 1
                }
            }
            return counts.entries.sortedByDescending { it.value }.take(40).map { it.key }
        }
    }

    private val thread = HandlerThread("clipper-screenshots").apply { start() }
    private val handler = Handler(thread.looper)
    /** Images with an id above this were added after the watcher started. */
    private var baselineId = Long.MAX_VALUE
    private val sentIds = LinkedHashSet<Long>()

    private val observer = object : ContentObserver(handler) {
        override fun onChange(selfChange: Boolean) {
            handler.removeCallbacks(scan)
            handler.postDelayed(scan, SETTLE_MS)
        }
    }

    private val scan = Runnable { scanNew() }

    fun start() {
        handler.post {
            baselineId = maxId()
            context.contentResolver.registerContentObserver(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true, observer,
            )
            Log.i(TAG, "Watching $folder for new images (after id $baselineId)")
        }
    }

    fun stop() {
        context.contentResolver.unregisterContentObserver(observer)
        handler.removeCallbacksAndMessages(null)
        thread.quitSafely()
    }

    private fun maxId(): Long {
        context.contentResolver.query(
            MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
            arrayOf(MediaStore.MediaColumns._ID),
            null, null,
            "${MediaStore.MediaColumns._ID} DESC",
        )?.use { c -> if (c.moveToFirst()) return c.getLong(0) }
        return 0
    }

    private fun scanNew() {
        val found = ArrayList<Pair<Long, String>>()
        try {
            if (Build.VERSION.SDK_INT < 29) {
                val trimmedFolder = folder.trimStart('/').trimEnd('/')
                if (trimmedFolder.isEmpty()) return
                @Suppress("DEPRECATION")
                val dirPrefix = Environment.getExternalStorageDirectory().absolutePath.trimEnd('/') +
                    "/" + trimmedFolder + "/"
                @Suppress("DEPRECATION")
                val dataCol = MediaStore.MediaColumns.DATA
                context.contentResolver.query(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    arrayOf(MediaStore.MediaColumns._ID, MediaStore.MediaColumns.DISPLAY_NAME, dataCol),
                    "${MediaStore.MediaColumns._ID} > ? AND $dataCol LIKE ?",
                    arrayOf(baselineId.toString(), "$dirPrefix%"),
                    "${MediaStore.MediaColumns._ID} ASC",
                )?.use { c ->
                    while (c.moveToNext()) {
                        val id = c.getLong(0)
                        if (id in sentIds) continue
                        val path = c.getString(2) ?: continue
                        if (!path.startsWith(dirPrefix)) continue
                        val remainder = path.removePrefix(dirPrefix)
                        if (remainder.isEmpty() || '/' in remainder) continue
                        if (File(path).length() <= 0L) continue
                        found.add(id to (c.getString(1) ?: "Screenshot_$id.png"))
                    }
                }
            } else {
                context.contentResolver.query(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    arrayOf(MediaStore.MediaColumns._ID, MediaStore.MediaColumns.DISPLAY_NAME),
                    "${MediaStore.MediaColumns._ID} > ? AND ${MediaStore.MediaColumns.RELATIVE_PATH} = ? " +
                        "AND ${MediaStore.MediaColumns.IS_PENDING} = 0",
                    arrayOf(baselineId.toString(), folder),
                    "${MediaStore.MediaColumns._ID} ASC",
                )?.use { c ->
                    while (c.moveToNext()) {
                        val id = c.getLong(0)
                        if (id !in sentIds) found.add(id to (c.getString(1) ?: "Screenshot_$id.png"))
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "Could not query new images", e)
            return
        }
        for ((id, name) in found) {
            // Pending rows are skipped above, so an id is sent once it is complete.
            sentIds.add(id)
            if (sentIds.size > 200) sentIds.remove(sentIds.first())
            val uri = ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id)
            val bytes = ClipImages.read(context, uri) ?: continue
            Log.i(TAG, "New screenshot $name (${bytes.size} bytes)")
            onNew(name, bytes)
        }
    }
}
