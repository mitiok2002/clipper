//! Device unlock key: the vault key kept in the OS keychain (desktop) or the
//! Android Keystore, so the app unlocks itself at launch and sync runs without
//! a PIN. The device's own lock screen protects it, like other keychain items.
//!
//! Turned off by the `remember_unlock` setting; then the PIN is asked at launch.

use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Runtime};
use tauri_plugin_clipper_secret::ClipperSecretExt;
use tracing::{info, warn};
use zeroize::Zeroizing;

use super::VaultManager;

/// Keeps the open vault's key. Failures only mean a PIN at the next launch.
pub async fn remember<R: Runtime>(app: &AppHandle<R>, manager: &VaultManager) {
    let Some(key) = manager.key_bytes() else {
        return;
    };
    let app = app.clone();
    // Keychain and Keystore calls block (a keychain prompt may even wait for the user).
    let result = spawn_blocking(move || app.clipper_secret().store_device_key(key.to_vec())).await;
    match result {
        Ok(Ok(())) => info!("Device unlock key saved"),
        Ok(Err(e)) => warn!("Could not save device unlock key: {}", e),
        Err(e) => warn!("Could not save device unlock key: {}", e),
    }
}

/// Keeps the key of a vault that has no other way to open (the `Device` method).
/// Unlike `remember`, failure is an error: without the key the vault is lost.
pub async fn store_required<R: Runtime>(app: &AppHandle<R>, manager: &VaultManager) -> Result<(), String> {
    let key = manager.key_bytes().ok_or("Vault is not open")?;
    let app = app.clone();
    spawn_blocking(move || app.clipper_secret().store_device_key(key.to_vec()))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    info!("Device key saved");
    Ok(())
}

/// Removes the kept key, if any.
pub async fn forget<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    match spawn_blocking(move || app.clipper_secret().delete_device_key()).await {
        Ok(Ok(())) => info!("Device unlock key removed"),
        Ok(Err(e)) => warn!("Could not remove device unlock key: {}", e),
        Err(e) => warn!("Could not remove device unlock key: {}", e),
    }
}

/// Opens the vault with the kept key. `None` when there is no usable key; a key
/// that no longer opens the vault (the vault was reset) is removed.
pub async fn open<R: Runtime>(app: &AppHandle<R>) -> Option<VaultManager> {
    let handle = app.clone();
    let opened = spawn_blocking(move || {
        let key = Zeroizing::new(
            handle
                .clipper_secret()
                .retrieve_device_key()
                .map_err(|e| e.to_string())?,
        );
        let mut manager = VaultManager::new();
        Ok::<_, String>(manager.open_with_key(&key).map(|()| manager).map_err(|e| e.to_string()))
    })
    .await;
    match opened {
        Ok(Ok(Ok(manager))) => Some(manager),
        Ok(Ok(Err(e))) => {
            warn!("Device unlock key does not open the vault: {}", e);
            forget(app).await;
            None
        }
        Ok(Err(e)) => {
            info!("No device unlock key: {}", e);
            None
        }
        Err(e) => {
            warn!("Unlock at launch failed: {}", e);
            None
        }
    }
}
