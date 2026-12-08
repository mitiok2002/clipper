package io.github.mitiok2002.clipper

import android.content.Context
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Starts the Rust sync core from [ClipperSyncService] without the app UI
 * (see headless.rs). The UI attaches to the running core when it opens.
 */
object ClipperCore {
    private const val TAG = "ClipperCore"

    // Same storage as the clipper-secret plugin's device key.
    private const val PREFS = "clipper_secret_prefs"
    private const val PREF_KEY = "device_key"
    private const val PREF_IV = "device_key_iv"
    private const val KEY_ALIAS = "io.github.mitiok2002.clipper.device.unlock"

    init {
        System.loadLibrary("clipper_app_lib")
    }

    @JvmStatic
    private external fun start(dataDir: String, deviceKey: ByteArray?): Boolean

    /** Starts the core once per process; later calls are ignored by the core. */
    fun start(context: Context) {
        try {
            val ok = start(context.dataDir.absolutePath, readDeviceKey(context))
            Log.i(TAG, "Core start requested: $ok")
        } catch (e: Throwable) {
            Log.w(TAG, "Could not start the core", e)
        }
    }

    /** The vault key kept on this device, or null (then the app asks for the PIN). */
    private fun readDeviceKey(context: Context): ByteArray? = try {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val encrypted = prefs.getString(PREF_KEY, null)
        val iv = prefs.getString(PREF_IV, null)
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val key = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        if (encrypted == null || iv == null || key == null) {
            null
        } else {
            val cipher = Cipher.getInstance(
                "${KeyProperties.KEY_ALGORITHM_AES}/${KeyProperties.BLOCK_MODE_GCM}/${KeyProperties.ENCRYPTION_PADDING_NONE}",
            )
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, Base64.decode(iv, Base64.NO_WRAP)))
            cipher.doFinal(Base64.decode(encrypted, Base64.NO_WRAP))
        }
    } catch (e: Exception) {
        Log.w(TAG, "Device key unreadable", e)
        null
    }
}
