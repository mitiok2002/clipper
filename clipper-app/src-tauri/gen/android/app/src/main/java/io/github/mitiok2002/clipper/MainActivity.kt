package io.github.mitiok2002.clipper

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    if (Build.VERSION.SDK_INT >= 33 &&
      checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
    ) {
      requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
    }
    // Opening the app turns background sync back on.
    ClipperSyncService.setEnabled(this, true)
    ClipperSyncService.start(this)
  }

  private var promptedThisLaunch = false

  override fun onWindowFocusChanged(hasFocus: Boolean) {
    super.onWindowFocusChanged(hasFocus)
    if (hasFocus) ClipboardReadActivity.readNow(this)
  }

  override fun onResume() {
    super.onResume()
    // Photo access may have been granted in system settings meanwhile.
    ClipperSyncService.onMediaPermissionChanged()
    // Once per launch, like Key Mapper: ask for copy detection if it is off.
    if (!promptedThisLaunch) {
      promptedThisLaunch = true
      window.decorView.postDelayed({ if (!isFinishing) AccessibilityPrompt.showIfNeeded(this) }, 800)
    }
  }
}
