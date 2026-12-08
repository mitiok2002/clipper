//! Mobile implementation bridging to native Android/iOS code.
//!
//! This module provides the Rust bridge that calls into:
//! - **Android**: Kotlin plugin using AndroidKeyStore + BiometricPrompt
//! - **iOS**: Swift plugin using Secure Enclave + LocalAuthentication

use serde::de::DeserializeOwned;
use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime,
};

use crate::error::Error;
use crate::models::*;

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_clipper_secret);

/// Initialize the mobile plugin by registering native code.
pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> crate::Result<ClipperSecret<R>> {
    #[cfg(target_os = "android")]
    let handle =
        api.register_android_plugin("io.github.mitiok2002.clipper.plugins.secret", "ClipperSecretPlugin")?;
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_clipper_secret)?;
    Ok(ClipperSecret(handle))
}

/// Access to the clipper-secret APIs for mobile platforms.
pub struct ClipperSecret<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> ClipperSecret<R> {
    /// Check what secure storage capabilities are available.
    ///
    /// Calls native code to check biometric hardware availability.
    pub fn check_availability(&self) -> crate::Result<SecretStorageStatus> {
        self.0
            .run_mobile_plugin("checkAvailability", ())
            .map_err(|e| self.map_plugin_error(e))
    }

    /// Store a secret using biometric-protected hardware storage.
    ///
    /// - **Android**: Shows BiometricPrompt, encrypts with TEE key
    /// - **iOS**: Stores in Keychain with Secure Enclave protection
    pub fn store_secret(&self, secret: Vec<u8>) -> crate::Result<()> {
        let _response: EmptyResponse = self
            .0
            .run_mobile_plugin("storeSecret", StoreSecretRequest { secret })
            .map_err(|e| self.map_plugin_error(e))?;
        Ok(())
    }

    /// Retrieve the secret from biometric-protected storage.
    ///
    /// - **Android**: Shows BiometricPrompt, decrypts with TEE key
    /// - **iOS**: Shows Face ID/Touch ID, retrieves from Secure Enclave
    pub fn retrieve_secret(&self) -> crate::Result<Vec<u8>> {
        let response: RetrieveSecretResponse = self
            .0
            .run_mobile_plugin("retrieveSecret", ())
            .map_err(|e| self.map_plugin_error(e))?;
        Ok(response.secret)
    }

    /// Delete the secret from biometric-protected storage.
    pub fn delete_secret(&self) -> crate::Result<()> {
        let _response: EmptyResponse = self
            .0
            .run_mobile_plugin("deleteSecret", ())
            .map_err(|e| self.map_plugin_error(e))?;
        Ok(())
    }

    /// Keep the vault key for unlocking at launch without a PIN.
    /// Android: encrypted with a Keystore key that needs no user authentication.
    pub fn store_device_key(&self, key: Vec<u8>) -> crate::Result<()> {
        let _response: EmptyResponse = self
            .0
            .run_mobile_plugin("storeDeviceKey", StoreSecretRequest { secret: key })
            .map_err(|e| self.map_plugin_error(e))?;
        Ok(())
    }

    /// The kept vault key, or `SecretNotFound`.
    pub fn retrieve_device_key(&self) -> crate::Result<Vec<u8>> {
        let response: RetrieveSecretResponse = self
            .0
            .run_mobile_plugin("retrieveDeviceKey", ())
            .map_err(|e| self.map_plugin_error(e))?;
        Ok(response.secret)
    }

    /// Forget the kept vault key. Succeeds if there is none.
    pub fn delete_device_key(&self) -> crate::Result<()> {
        let _response: EmptyResponse = self
            .0
            .run_mobile_plugin("deleteDeviceKey", ())
            .map_err(|e| self.map_plugin_error(e))?;
        Ok(())
    }

    /// Map native plugin errors to our error type.
    ///
    /// Native code returns structured errors that we parse here.
    fn map_plugin_error(&self, err: tauri::plugin::mobile::PluginInvokeError) -> Error {
        let msg = err.to_string();

        // Parse error codes from native plugins
        if msg.contains("NOT_AVAILABLE") {
            Error::NotAvailable(msg)
        } else if msg.contains("AUTH_FAILED") {
            Error::AuthenticationFailed(msg)
        } else if msg.contains("BIOMETRIC_CHANGED") {
            Error::BiometricEnrollmentChanged
        } else if msg.contains("NO_BIOMETRICS") {
            Error::NoBiometricsEnrolled
        } else if msg.contains("NOT_FOUND") {
            Error::SecretNotFound
        } else if msg.contains("ACCESS_DENIED") {
            Error::AccessDenied
        } else if msg.contains("USER_CANCELLED") {
            Error::UserCancelled
        } else {
            Error::PluginInvoke(msg)
        }
    }
}
