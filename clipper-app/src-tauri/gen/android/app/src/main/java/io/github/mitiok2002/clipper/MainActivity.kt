package io.github.mitiok2002.clipper

import android.Manifest
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.WindowCompat
import androidx.lifecycle.ProcessLifecycleInitializer
import androidx.startup.AppInitializer
import java.lang.ref.WeakReference

class MainActivity : TauriActivity() {
  companion object {
    @Volatile
    private var current: WeakReference<MainActivity>? = null

    @Volatile
    private var lastTheme: String = "system"

    fun applyTheme(theme: String) {
      lastTheme = theme
      val activity = current?.get() ?: return
      activity.runOnUiThread {
        val window = activity.window ?: return@runOnUiThread
        val controller = WindowCompat.getInsetsController(window, window.decorView)
        val isLight = when (theme) {
          "light" -> true
          "dark" -> false
          else -> (activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) != Configuration.UI_MODE_NIGHT_YES
        }
        controller.isAppearanceLightStatusBars = isLight
        controller.isAppearanceLightNavigationBars = isLight
      }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    if (Build.VERSION.SDK_INT >= 29) {
      enableEdgeToEdge()
    }
    try {
      AppInitializer.getInstance(applicationContext).initializeComponent(ProcessLifecycleInitializer::class.java)
    } catch (_: Throwable) {}
    super.onCreate(savedInstanceState)
    current = WeakReference(this)
    applyTheme(lastTheme)
    if (Build.VERSION.SDK_INT >= 33 &&
      checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
    ) {
      requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
    }
    if (Build.VERSION.SDK_INT < 29 &&
      checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED
    ) {
      requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), 2)
    }
    // Opening the app turns background sync back on.
    ClipperSyncService.setEnabled(this, true)
    ClipperSyncService.start(this)
  }

  override fun onWindowFocusChanged(hasFocus: Boolean) {
    super.onWindowFocusChanged(hasFocus)
    if (hasFocus) ClipboardReadActivity.readNow(this)
  }

  override fun onResume() {
    super.onResume()
    applyTheme(lastTheme)
    // Photo access may have been granted in system settings meanwhile.
    ClipperSyncService.onMediaPermissionChanged()
    ClipperSyncService.reportAccessibilityStatus()
  }

  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    applyTheme(lastTheme)
  }
}
