//! Device unlock key: the vault key kept in secure storage so the app unlocks
//! itself at launch and sync runs without a PIN.
//!
//! Storage backend:
//! - Android, Windows, Linux, and macOS builds signed with an Apple Team ID:
//!   OS Keychain / Android Keystore via `tauri-plugin-clipper-secret`.
//! - macOS builds without an Apple Team ID (unsigned or ad-hoc signed, e.g.
//!   local dev / GitHub builds): a `0600` file `device-key.bin` in the app
//!   data directory (`~/Library/Application Support/...`), avoiding macOS
//!   Keychain ACL prompts on every rebuild.
//!
//! Turned off by the `remember_unlock` setting; then the PIN is asked at launch.

use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Runtime};
use tauri_plugin_clipper_secret::ClipperSecretExt;
use tracing::{info, warn};
use zeroize::Zeroizing;

use super::VaultManager;

#[cfg(target_os = "macos")]
const KEY_FILE_NAME: &str = "device-key.bin";

/// Returns `true` when `codesign -dv` stderr reports a real Apple Team ID
/// (i.e. a `TeamIdentifier=` line whose value is neither empty nor `"not set"`).
#[cfg(any(target_os = "macos", test))]
fn parse_has_team_id(stderr: &str) -> bool {
    stderr.lines().any(|line| {
        line.trim()
            .strip_prefix("TeamIdentifier=")
            .is_some_and(|val| {
                let val = val.trim();
                !val.is_empty() && val != "not set"
            })
    })
}

/// Detects (and caches) whether the running macOS binary is signed with an
/// Apple Developer Team ID.
#[cfg(target_os = "macos")]
fn has_apple_team_id() -> bool {
    static HAS_APPLE_TEAM_ID: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS_APPLE_TEAM_ID.get_or_init(|| {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let Ok(output) = std::process::Command::new("/usr/bin/codesign")
            .arg("-dv")
            .arg(&exe)
            .output()
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let has_id = parse_has_team_id(&stderr);
        tracing::debug!("macOS codesign TeamIdentifier present: {}", has_id);
        has_id
    })
}

/// Returns `true` on macOS builds without an Apple Team ID (where Keychain
/// ACLs break across ad-hoc/unsigned rebuilds), `false` on all other builds.
fn use_file_backend() -> bool {
    #[cfg(target_os = "macos")]
    {
        !has_apple_team_id()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
fn key_file_path() -> Result<std::path::PathBuf, String> {
    crate::storage::get_data_dir()
        .map(|dir| dir.join(KEY_FILE_NAME))
        .map_err(|e| e.to_string())
}

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn write_key_file_at(path: &std::path::Path, key: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(key).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn read_key_file_at(path: &std::path::Path) -> Option<Zeroizing<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) if !bytes.is_empty() => Some(Zeroizing::new(bytes)),
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            warn!("Could not read device unlock key file {}: {}", path.display(), e);
            None
        }
    }
}

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn delete_key_file_at(path: &std::path::Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => warn!("Could not delete device unlock key file {}: {}", path.display(), e),
    }
}

/// Keeps the open vault's key. Failures only mean a PIN at the next launch.
pub async fn remember<R: Runtime>(app: &AppHandle<R>, manager: &VaultManager) {
    let Some(key) = manager.key_bytes() else {
        return;
    };
    if use_file_backend() {
        #[cfg(target_os = "macos")]
        {
            match key_file_path().and_then(|path| write_key_file_at(&path, &key)) {
                Ok(()) => info!("Device unlock key saved"),
                Err(e) => warn!("Could not save device unlock key: {}", e),
            }
            return;
        }
    }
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
    if use_file_backend() {
        #[cfg(target_os = "macos")]
        {
            let path = key_file_path()?;
            write_key_file_at(&path, &key)?;
            info!("Device key saved");
            return Ok(());
        }
    }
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
    if use_file_backend() {
        #[cfg(target_os = "macos")]
        {
            match key_file_path() {
                Ok(path) => {
                    delete_key_file_at(&path);
                    info!("Device unlock key removed");
                }
                Err(e) => warn!("Could not remove device unlock key: {}", e),
            }
            return;
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(path) = key_file_path() {
        delete_key_file_at(&path);
    }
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
    if use_file_backend() {
        #[cfg(target_os = "macos")]
        return open_with_key_file(app).await;
    }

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
            #[cfg(target_os = "macos")]
            if let Some(manager) = migrate_key_file_to_keychain(app).await {
                return Some(manager);
            }
            info!("No device unlock key: {}", e);
            None
        }
        Err(e) => {
            warn!("Unlock at launch failed: {}", e);
            None
        }
    }
}

#[cfg(target_os = "macos")]
async fn open_with_key_file<R: Runtime>(app: &AppHandle<R>) -> Option<VaultManager> {
    let path = match key_file_path() {
        Ok(path) => path,
        Err(e) => {
            warn!("Could not resolve device unlock key path: {}", e);
            return None;
        }
    };

    if let Some(key) = read_key_file_at(&path) {
        let mut manager = VaultManager::new();
        return match manager.open_with_key(&key) {
            Ok(()) => Some(manager),
            Err(e) => {
                warn!("Device unlock key does not open the vault: {}", e);
                delete_key_file_at(&path);
                None
            }
        };
    }

    // One-time migration from an existing Keychain entry when `device-key.bin`
    // does not exist yet.
    let handle = app.clone();
    let migrated = spawn_blocking(move || {
        let key = Zeroizing::new(
            handle
                .clipper_secret()
                .retrieve_device_key()
                .map_err(|e| e.to_string())?,
        );
        let mut manager = VaultManager::new();
        match manager.open_with_key(&key) {
            Ok(()) => {
                if let Err(e) = write_key_file_at(&path, &key) {
                    warn!("Migrated key opened vault, but failed to write key file: {}", e);
                } else {
                    info!("Migrated device unlock key from Keychain to file");
                    if let Err(e) = handle.clipper_secret().delete_device_key() {
                        warn!("Could not delete migrated Keychain item: {}", e);
                    }
                }
                Ok::<_, String>(Ok(manager))
            }
            Err(e) => {
                let _ = handle.clipper_secret().delete_device_key();
                Ok(Err(e.to_string()))
            }
        }
    })
    .await;

    match migrated {
        Ok(Ok(Ok(manager))) => Some(manager),
        Ok(Ok(Err(e))) => {
            warn!("Device unlock key does not open the vault: {}", e);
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

#[cfg(target_os = "macos")]
async fn migrate_key_file_to_keychain<R: Runtime>(app: &AppHandle<R>) -> Option<VaultManager> {
    let path = key_file_path().ok()?;
    let key = read_key_file_at(&path)?;
    let mut manager = VaultManager::new();
    match manager.open_with_key(&key) {
        Ok(()) => {
            let handle = app.clone();
            let key_vec = key.to_vec();
            match spawn_blocking(move || handle.clipper_secret().store_device_key(key_vec)).await {
                Ok(Ok(())) => {
                    delete_key_file_at(&path);
                    info!("Migrated device unlock key from file to Keychain");
                }
                Ok(Err(e)) => warn!("Could not migrate device unlock key to Keychain: {}", e),
                Err(e) => warn!("Could not migrate device unlock key to Keychain: {}", e),
            }
            Some(manager)
        }
        Err(e) => {
            warn!("Device unlock key file does not open the vault: {}", e);
            delete_key_file_at(&path);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_has_team_id_recognizes_real_team_id_and_rejects_not_set() {
        let apple_signed = "\
Executable=/Applications/Clipper.app/Contents/MacOS/clipper-app
Identifier=io.github.mitiok2002.clipper
TeamIdentifier=ABCDE12345
Runtime Version=26.5.0
";
        assert!(parse_has_team_id(apple_signed));

        let ad_hoc_signed = "\
Executable=/Applications/Clipper.app/Contents/MacOS/clipper-app
Identifier=io.github.mitiok2002.clipper
TeamIdentifier=not set
Runtime Version=26.5.0
";
        assert!(!parse_has_team_id(ad_hoc_signed));

        assert!(!parse_has_team_id("TeamIdentifier=\n"));
        assert!(!parse_has_team_id("TeamIdentifier=   \n"));
        assert!(!parse_has_team_id("code object is not signed at all\n"));
    }

    #[cfg(unix)]
    #[test]
    fn key_file_roundtrip_sets_0600_permissions_and_deletes() {
        use std::os::unix::fs::PermissionsExt;

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "clipper-device-key-test-{}-{}",
            std::process::id(),
            unique
        ));
        let path = root.join("nested").join("device-key.bin");

        assert!(read_key_file_at(&path).is_none());

        let key = b"0123456789abcdef0123456789abcdef";
        write_key_file_at(&path, key).expect("write_key_file_at should succeed");

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(read_key_file_at(&path).as_deref().map(Vec::as_slice), Some(key.as_slice()));

        let key2 = b"fedcba9876543210fedcba9876543210";
        write_key_file_at(&path, key2).expect("overwrite should succeed");
        let mode2 = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode2, 0o600);
        assert_eq!(read_key_file_at(&path).as_deref().map(Vec::as_slice), Some(key2.as_slice()));

        delete_key_file_at(&path);
        assert!(!path.exists());
        assert!(read_key_file_at(&path).is_none());
        delete_key_file_at(&path);

        let _ = std::fs::remove_dir_all(&root);
    }
}
