//! Encrypted on-disk storage for full-resolution clipboard history images.
//!
//! Each image is stored individually under `<data_dir>/history_images/<hash>.enc`
//! using AES-256-GCM with the vault key and format `[12-byte nonce][ciphertext + 16-byte tag]`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use rand::Rng;

use crate::error::{ClipperError, Result};
use crate::storage::get_data_dir;
use crate::vault::VaultKey;

/// Nonce size for AES-GCM (96 bits = 12 bytes).
const NONCE_SIZE: usize = 12;

/// Subdirectory under data_dir storing encrypted history images.
const HISTORY_IMAGES_DIR_NAME: &str = "history_images";

/// Maximum accepted hash length (e.g. up to SHA-512 hex = 128 chars).
const MAX_HASH_LEN: usize = 128;

/// Returns true iff `hash` is a non-empty hex string up to 128 characters.
pub fn is_valid_hash(hash: &str) -> bool {
    !hash.is_empty() && hash.len() <= MAX_HASH_LEN && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_and_normalize_hash(hash: &str) -> Result<String> {
    if !is_valid_hash(hash) {
        return Err(ClipperError::InvalidInput("Invalid image hash".into()));
    }
    Ok(hash.to_ascii_lowercase())
}

/// Returns the default directory for persisted history images.
pub fn get_history_images_dir() -> Result<PathBuf> {
    Ok(get_data_dir()?.join(HISTORY_IMAGES_DIR_NAME))
}

/// Saves encrypted image bytes for `hash` in `dir`, if not already present.
pub fn save_image_in_dir(dir: &Path, hash: &str, bytes: &[u8], key: &VaultKey) -> Result<()> {
    let normalized = validate_and_normalize_hash(hash)?;
    let final_path = dir.join(format!("{normalized}.enc"));
    if final_path.exists() {
        return Ok(());
    }

    if !dir.exists() {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(dir)?.permissions();
            perms.set_mode(0o700);
            std::fs::set_permissions(dir, perms)?;
        }
    }

    let cipher = Aes256Gcm::new_from_slice(key.as_bytes())
        .map_err(|e| ClipperError::Encryption(format!("Invalid key: {e}")))?;

    let mut nonce_bytes = [0u8; NONCE_SIZE];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from(nonce_bytes);

    let ciphertext = cipher
        .encrypt(&nonce, bytes)
        .map_err(|e| ClipperError::Encryption(format!("Image encryption failed: {e}")))?;

    let mut output = Vec::with_capacity(NONCE_SIZE + ciphertext.len());
    output.extend_from_slice(&nonce_bytes);
    output.extend_from_slice(&ciphertext);

    let temp_path = dir.join(format!("{normalized}.enc.tmp"));
    let write_res = (|| -> Result<()> {
        std::fs::write(&temp_path, &output)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&temp_path)?.permissions();
            perms.set_mode(0o600);
            std::fs::set_permissions(&temp_path, perms)?;
        }
        std::fs::rename(&temp_path, &final_path)?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&temp_path);
        return Err(e);
    }

    Ok(())
}

/// Loads and decrypts image bytes for `hash` from `dir`. Returns `Ok(None)` if absent.
pub fn load_image_in_dir(dir: &Path, hash: &str, key: &VaultKey) -> Result<Option<Vec<u8>>> {
    let normalized = validate_and_normalize_hash(hash)?;
    let path = dir.join(format!("{normalized}.enc"));
    let encrypted = match std::fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };

    if encrypted.len() < NONCE_SIZE {
        return Err(ClipperError::Storage("Persisted image file too short".into()));
    }

    let (nonce_bytes, ciphertext) = encrypted.split_at(NONCE_SIZE);
    let nonce = Nonce::try_from(nonce_bytes)
        .map_err(|_| ClipperError::Storage("Persisted image nonce invalid".into()))?;

    let cipher = Aes256Gcm::new_from_slice(key.as_bytes())
        .map_err(|e| ClipperError::Encryption(format!("Invalid key: {e}")))?;

    let plaintext = cipher
        .decrypt(&nonce, ciphertext)
        .map_err(|_| ClipperError::Encryption("Failed to decrypt persisted image".into()))?;

    Ok(Some(plaintext))
}

/// Removes `.tmp` files and any `.enc` files whose lowercase stem is not in `keep_hashes`.
/// Returns the number of `.enc` files removed.
pub fn prune_images_in_dir(dir: &Path, keep_hashes: &HashSet<String>) -> Result<usize> {
    if !dir.exists() {
        return Ok(0);
    }

    let keep: HashSet<String> = keep_hashes
        .iter()
        .map(|h| h.to_ascii_lowercase())
        .collect();
    let mut removed = 0;

    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        if name.ends_with(".tmp") {
            let _ = std::fs::remove_file(&path);
        } else if name.ends_with(".enc") {
            let keep_it = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .is_some_and(|stem| keep.contains(&stem));
            if !keep_it {
                std::fs::remove_file(&path)?;
                removed += 1;
            }
        }
    }

    Ok(removed)
}

/// Deletes `dir` and all persisted images inside it, if it exists.
pub fn clear_all_images_in_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// Saves encrypted image bytes for `hash` in the default history images directory.
pub fn save_image(hash: &str, bytes: &[u8], key: &VaultKey) -> Result<()> {
    let dir = get_history_images_dir()?;
    save_image_in_dir(&dir, hash, bytes, key)
}

/// Loads and decrypts image bytes for `hash` from the default history images directory.
pub fn load_image(hash: &str, key: &VaultKey) -> Result<Option<Vec<u8>>> {
    let dir = get_history_images_dir()?;
    load_image_in_dir(&dir, hash, key)
}

/// Prunes stale `.tmp` files and unlisted `.enc` files in the default history images directory.
pub fn prune_images(keep_hashes: &HashSet<String>) -> Result<usize> {
    let dir = get_history_images_dir()?;
    prune_images_in_dir(&dir, keep_hashes)
}

/// Deletes the default history images directory and all persisted images.
pub fn clear_all_images() -> Result<()> {
    let dir = get_history_images_dir()?;
    clear_all_images_in_dir(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "clipper_image_store_test_{label}_{}_{id}",
            std::process::id()
        ))
    }

    #[test]
    fn roundtrip_save_and_load_encrypted_and_reject_wrong_key() {
        let dir = unique_temp_dir("roundtrip");
        let _ = clear_all_images_in_dir(&dir);

        let key = VaultKey::from_slice(&[0x11u8; 32]);
        let wrong_key = VaultKey::from_slice(&[0x22u8; 32]);
        let hash = "ABCDEF0123456789abcdef0123456789";
        let plaintext = b"\x89PNG\r\n\x1a\nfake-image-payload-bytes";

        save_image_in_dir(&dir, hash, plaintext, &key).expect("save image");

        let enc_path = dir.join("abcdef0123456789abcdef0123456789.enc");
        assert!(enc_path.exists());
        let on_disk = std::fs::read(&enc_path).expect("read encrypted file");
        assert_ne!(on_disk.as_slice(), plaintext);
        assert!(on_disk.len() >= NONCE_SIZE + plaintext.len() + 16);

        let loaded = load_image_in_dir(&dir, hash, &key)
            .expect("load image")
            .expect("image should exist");
        assert_eq!(loaded, plaintext);

        // Wrong key must fail decryption
        assert!(load_image_in_dir(&dir, hash, &wrong_key).is_err());

        // Missing hash returns Ok(None)
        assert_eq!(
            load_image_in_dir(&dir, "deadbeef", &key).expect("missing image"),
            None
        );

        clear_all_images_in_dir(&dir).expect("cleanup");
    }

    #[test]
    fn rejects_invalid_hashes() {
        let dir = unique_temp_dir("invalid_hash");
        let key = VaultKey::from_slice(&[0x33u8; 32]);
        let too_long = "a".repeat(129);

        for bad in ["", "../evil", "..\\evil", "xyz123", "abc def", &too_long] {
            assert!(!is_valid_hash(bad), "expected invalid hash: {bad}");
            assert!(matches!(
                save_image_in_dir(&dir, bad, b"data", &key),
                Err(ClipperError::InvalidInput(_))
            ));
            assert!(matches!(
                load_image_in_dir(&dir, bad, &key),
                Err(ClipperError::InvalidInput(_))
            ));
        }

        assert!(is_valid_hash(&"f".repeat(128)));
        let _ = clear_all_images_in_dir(&dir);
    }

    #[test]
    fn prune_retains_keep_hashes_and_deletes_unlisted_and_tmp_files() {
        let dir = unique_temp_dir("prune");
        let _ = clear_all_images_in_dir(&dir);

        let key = VaultKey::from_slice(&[0x44u8; 32]);
        save_image_in_dir(&dir, "aaaa1111", b"img1", &key).unwrap();
        save_image_in_dir(&dir, "bbbb2222", b"img2", &key).unwrap();
        save_image_in_dir(&dir, "cccc3333", b"img3", &key).unwrap();
        std::fs::write(dir.join("stale.enc.tmp"), b"partial").unwrap();

        let keep: HashSet<String> = ["AAAA1111".to_string(), "cccc3333".to_string()]
            .into_iter()
            .collect();
        let removed = prune_images_in_dir(&dir, &keep).expect("prune");
        assert_eq!(removed, 1);

        assert!(dir.join("aaaa1111.enc").exists());
        assert!(!dir.join("bbbb2222.enc").exists());
        assert!(dir.join("cccc3333.enc").exists());
        assert!(!dir.join("stale.enc.tmp").exists());

        // Pruning non-existent dir returns 0
        clear_all_images_in_dir(&dir).unwrap();
        assert_eq!(prune_images_in_dir(&dir, &keep).unwrap(), 0);
    }

    #[test]
    fn clear_all_images_removes_dir_and_is_idempotent() {
        let dir = unique_temp_dir("clear");
        let _ = clear_all_images_in_dir(&dir);

        let key = VaultKey::from_slice(&[0x55u8; 32]);
        save_image_in_dir(&dir, "1234abcd", b"img", &key).unwrap();
        assert!(dir.exists());

        clear_all_images_in_dir(&dir).expect("clear existing dir");
        assert!(!dir.exists());

        // Idempotent when missing
        clear_all_images_in_dir(&dir).expect("clear missing dir");
    }
}
