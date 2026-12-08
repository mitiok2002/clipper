package io.github.mitiok2002.clipper

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.appcompat.app.AlertDialog

/**
 * Asks the user to turn on [ClipperAccessibilityService] (copy detection), the way
 * Key Mapper does: explain, then open the accessibility settings scrolled to our
 * service. Apps installed outside Google Play first need "Allow restricted settings"
 * on Android 13+, so that path is offered too.
 */
object AccessibilityPrompt {
    private const val PREFS = "clipper"
    private const val PREF_NEVER_ASK = "a11y_never_ask"

    private fun component(context: Context) =
        ComponentName(context, ClipperAccessibilityService::class.java)

    fun isEnabled(context: Context): Boolean {
        val enabled = Settings.Secure.getString(
            context.contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES,
        ) ?: return false
        val ours = component(context)
        return enabled.split(':').any { ComponentName.unflattenFromString(it) == ours }
    }

    private fun isSideloaded(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false
        val installer = try {
            context.packageManager.getInstallSourceInfo(context.packageName).installingPackageName
        } catch (_: Exception) {
            null
        }
        return installer != "com.android.vending"
    }

    fun showIfNeeded(activity: Activity) {
        val prefs = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (isEnabled(activity) || prefs.getBoolean(PREF_NEVER_ASK, false)) return

        val sideloaded = isSideloaded(activity)
        val message = buildString {
            append(activity.getString(R.string.a11y_prompt_message))
            if (sideloaded) {
                append("\n\n")
                append(activity.getString(R.string.a11y_prompt_restricted))
            }
        }
        val builder = AlertDialog.Builder(activity)
            .setTitle(R.string.a11y_prompt_title)
            .setMessage(message)
            .setPositiveButton(R.string.a11y_prompt_open) { _, _ -> openAccessibilitySettings(activity) }
            .setNegativeButton(R.string.a11y_prompt_later, null)
        if (sideloaded) {
            // On sideloaded installs "Allow restricted settings" is the step people miss.
            builder.setNeutralButton(R.string.a11y_prompt_app_info) { _, _ -> openAppInfo(activity) }
        } else {
            builder.setNeutralButton(R.string.a11y_prompt_never) { _, _ ->
                prefs.edit().putBoolean(PREF_NEVER_ASK, true).apply()
            }
        }
        builder.show()
    }

    fun openAccessibilitySettings(context: Context) {
        val key = component(context).flattenToString()
        val intent = Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).apply {
            // Asks Settings to scroll to / highlight our service (AOSP and most OEMs).
            putExtra(":settings:fragment_args_key", key)
            putExtra(":settings:show_fragment_args", Bundle().apply {
                putString(":settings:fragment_args_key", key)
            })
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            context.startActivity(intent)
        } catch (_: ActivityNotFoundException) {
        }
    }

    private fun openAppInfo(context: Context) {
        val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
            .setData(Uri.fromParts("package", context.packageName, null))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            context.startActivity(intent)
        } catch (_: ActivityNotFoundException) {
        }
    }
}
