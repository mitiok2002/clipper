package io.github.mitiok2002.clipper

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.Log
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity

/**
 * Invisible FragmentActivity that displays Android's BiometricPrompt
 * and reports the authentication result back to [ClipperSyncService].
 */
class BiometricAuthActivity : FragmentActivity() {

    companion object {
        private const val TAG = "ClipperBiometric"
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_SUBTITLE = "subtitle"
        private const val AUTHENTICATORS =
            BiometricManager.Authenticators.BIOMETRIC_STRONG or
                BiometricManager.Authenticators.BIOMETRIC_WEAK or
                BiometricManager.Authenticators.DEVICE_CREDENTIAL

        fun isAvailable(context: Context): Boolean =
            BiometricManager.from(context).canAuthenticate(
                BiometricManager.Authenticators.BIOMETRIC_STRONG or
                    BiometricManager.Authenticators.BIOMETRIC_WEAK,
            ) == BiometricManager.BIOMETRIC_SUCCESS

        fun start(context: Context, title: String, subtitle: String): Boolean = try {
            context.startActivity(
                Intent(context, BiometricAuthActivity::class.java)
                    .putExtra(EXTRA_TITLE, title)
                    .putExtra(EXTRA_SUBTITLE, subtitle)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION),
            )
            true
        } catch (e: Exception) {
            Log.w(TAG, "Could not open biometric prompt", e)
            false
        }
    }

    private var reported = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        overridePendingTransition(0, 0)
        if (savedInstanceState != null) return

        val title = intent.getStringExtra(EXTRA_TITLE)?.ifBlank { "Clipper" } ?: "Clipper"
        val subtitle = intent.getStringExtra(EXTRA_SUBTITLE) ?: ""

        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                reportAndFinish(true, null)
            }

            override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                reportAndFinish(false, errString.toString())
            }
        }

        try {
            val builder = BiometricPrompt.PromptInfo.Builder()
                .setTitle(title)
                .setAllowedAuthenticators(AUTHENTICATORS)
            if (subtitle.isNotEmpty()) {
                builder.setSubtitle(subtitle)
            }
            BiometricPrompt(this, ContextCompat.getMainExecutor(this), callback)
                .authenticate(builder.build())
        } catch (e: Exception) {
            Log.w(TAG, "BiometricPrompt failed", e)
            reportAndFinish(false, e.message ?: "Biometric authentication failed")
        }
    }

    override fun onDestroy() {
        if (isFinishing && !reported) {
            reported = true
            ClipperSyncService.onBiometricResult(false, "Authentication cancelled")
        }
        super.onDestroy()
    }

    private fun reportAndFinish(ok: Boolean, error: String?) {
        if (!reported) {
            reported = true
            ClipperSyncService.onBiometricResult(ok, error)
        }
        finish()
        overridePendingTransition(0, 0)
    }
}
