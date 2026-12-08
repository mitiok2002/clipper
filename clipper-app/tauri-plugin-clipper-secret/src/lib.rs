//! Tauri plugin for secure secret storage across all platforms.
//!
//! This plugin provides a unified API for storing secrets using:
//! - **Android**: AndroidKeyStore with BiometricPrompt (TEE/StrongBox)
//! - **iOS**: Keychain with Secure Enclave
//! - **macOS**: Keychain Access
//! - **Windows**: Credential Manager
//! - **Linux**: Secret Service API (GNOME Keyring, KWallet)

use tauri::{
    plugin::{Builder, TauriPlugin},
    Manager, Runtime,
};

pub use models::*;

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;

mod commands;
mod error;
mod models;

pub use error::{Error, Result};

#[cfg(desktop)]
use desktop::ClipperSecret;
#[cfg(mobile)]
use mobile::ClipperSecret;

/// Extensions to [`tauri::App`], [`tauri::AppHandle`] and [`tauri::Window`] to access the clipper-secret APIs.
pub trait ClipperSecretExt<R: Runtime> {
    fn clipper_secret(&self) -> &ClipperSecret<R>;
}

impl<R: Runtime, T: Manager<R>> ClipperSecretExt<R> for T {
    fn clipper_secret(&self) -> &ClipperSecret<R> {
        self.state::<ClipperSecret<R>>().inner()
    }
}

/// Initializes the plugin.
///
/// Add this to your Tauri app builder:
/// ```ignore
/// tauri::Builder::default()
///     .plugin(tauri_plugin_clipper_secret::init())
/// ```
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("clipper-secret")
        .invoke_handler(tauri::generate_handler![
            commands::check_availability,
            commands::store_secret,
            commands::retrieve_secret,
            commands::delete_secret,
        ])
        .setup(|app, api| {
            #[cfg(mobile)]
            let clipper_secret = mobile::init(app, api)?;
            #[cfg(desktop)]
            let clipper_secret = desktop::init(app, api)?;
            app.manage(clipper_secret);
            Ok(())
        })
        .build()
}
