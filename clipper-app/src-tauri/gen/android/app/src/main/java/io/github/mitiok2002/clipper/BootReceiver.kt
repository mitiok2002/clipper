package io.github.mitiok2002.clipper

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * Starts background sync after the phone boots (and is first unlocked) and after
 * the app is updated, without opening the app. The service starts the Rust core.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> {
                Log.i("ClipperBoot", "Starting sync after ${intent.action}")
                ClipperSyncService.start(context)
            }
        }
    }
}
