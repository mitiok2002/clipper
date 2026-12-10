package io.github.mitiok2002.clipper

import android.accessibilityservice.AccessibilityService
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.accessibility.AccessibilityEvent

/**
 * Optional: detects copy actions in other apps and triggers [ClipboardReadActivity],
 * so copies reach paired devices without opening Clipper.
 *
 * Signals used: a click on a "Copy" button or menu item, the "Copied" announcement
 * of the system clipboard overlay (Android 13+, after every copy), and "Copied" toasts.
 * It never reads screen content beyond the text of these events.
 */
class ClipperAccessibilityService : AccessibilityService() {

    private val handler = Handler(Looper.getMainLooper())
    private var lastTrigger = 0L

    private val copyWords = listOf("copy", "cut", "копировать", "скопировать", "вырезать")
    private val copiedWords = listOf("copied", "clipboard", "скопирован", "буфер")
    private val systemUiIgnoreWords = listOf(
        "блокировка экрана",
        "lock screen",
        "шторка",
        "уведомлен",
        "notification",
        "quick settings",
        "быстрые настройки",
        "громкост",
        "volume",
        "выключен",
        "питани",
        "power",
        "скриншот",
        "screenshot",
        "разблокирован",
        "сканирование",
    )

    override fun onAccessibilityEvent(event: AccessibilityEvent) {
        val pkg = event.packageName?.toString() ?: return
        if (pkg == packageName) return

        val text = buildString {
            event.text?.forEach { append(it).append(' ') }
            event.contentDescription?.let { append(it) }
        }.lowercase()
        val className = event.className?.toString()?.lowercase() ?: ""

        val isCopy = when (event.eventType) {
            AccessibilityEvent.TYPE_VIEW_CLICKED -> copyWords.any { text.contains(it) }
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED -> {
                val trimmed = text.trim()
                (pkg == "com.android.systemui" &&
                    event.contentChangeTypes == 0 &&
                    (className.contains("clipboard") ||
                        copiedWords.any { trimmed.contains(it) } ||
                        (className == "android.widget.framelayout" &&
                            trimmed.isNotEmpty() &&
                            systemUiIgnoreWords.none { trimmed.contains(it) }))) ||
                    copiedWords.any { trimmed.contains(it) }
            }
            // Android 13+: the system clipboard overlay announces "Copied" after every copy.
            AccessibilityEvent.TYPE_ANNOUNCEMENT,
            AccessibilityEvent.TYPE_NOTIFICATION_STATE_CHANGED -> copiedWords.any { text.contains(it) }
            else -> false
        }
        if (!isCopy) return

        val fromClick = event.eventType == AccessibilityEvent.TYPE_VIEW_CLICKED
        val now = SystemClock.elapsedRealtime()
        if (!fromClick && ClipperSyncService.isRecentSelfClipboardWrite(now)) return

        if (now - lastTrigger < 800) return
        lastTrigger = now
        // Give the source app time to finish writing the clipboard.
        handler.postDelayed({
            if (!fromClick && ClipperSyncService.isRecentSelfClipboardWrite()) return@postDelayed
            startActivity(ClipboardReadActivity.intent(this))
        }, 250)
    }

    override fun onInterrupt() {}
}
