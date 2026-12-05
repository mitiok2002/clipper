//! Sending files to paired devices and saving the ones they send: shared files,
//! files dropped on the desktop window, new phone screenshots.
//!
//! A file travels as a `ClipboardMessage` with `file_name` set, encrypted per peer
//! like clipboard content, but it is saved to disk instead of put on the clipboard.

#![cfg_attr(mobile, allow(dead_code))]

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use tauri::{AppHandle, Emitter, Manager};
use tracing::{info, warn};

use crate::network::{ClipboardMessage, NetworkCommand};
use crate::state::AppState;

/// Largest file sent in one message. Gossipsub carries up to 24 MB, and the
/// encrypted bytes are base64-encoded on the wire (+33%).
pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Encrypts the file for each paired device and broadcasts it. Returns how many
/// devices it was sent to. Files are not buffered for offline devices.
pub async fn send_file(
    app: &AppHandle,
    name: &str,
    mime: Option<&str>,
    bytes: Vec<u8>,
) -> Result<usize, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!(
            "{} is too large to send ({} MB, the limit is {} MB)",
            name,
            bytes.len() / (1024 * 1024),
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    let state = app.state::<AppState>();
    let identity = state
        .device_identity
        .read()
        .await
        .clone()
        .ok_or("Not ready yet: unlock the app first")?;
    let tx = state
        .network_command_tx
        .read()
        .await
        .clone()
        .ok_or("Network is not running")?;
    let peers = state.paired_peers.read().await.clone();
    if peers.is_empty() {
        return Err("No paired devices".into());
    }

    let name = sanitize_name(name);
    let mime = mime
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| guess_mime(&name).to_string());
    let hash = crate::security::hash_bytes(&bytes);
    let mut sent = 0;
    for peer in &peers {
        let encrypted = match crate::security::encrypt_content(&bytes, &peer.shared_secret) {
            Ok(e) => e,
            Err(e) => {
                warn!("Failed to encrypt {} for {}: {}", name, peer.device_name, e);
                continue;
            }
        };
        let message = ClipboardMessage {
            id: uuid::Uuid::new_v4().to_string(),
            content_hash: hash.clone(),
            encrypted_content: encrypted,
            timestamp: Utc::now(),
            origin_device_id: identity.device_id.clone(),
            origin_device_name: identity.device_name.clone(),
            content_type: Some(mime.clone()),
            file_name: Some(name.clone()),
        };
        if tx.send(NetworkCommand::BroadcastClipboard { message }).await.is_ok() {
            sent += 1;
        }
    }
    info!("File {} ({} bytes) sent to {} device(s)", name, bytes.len(), sent);
    let _ = app.emit(
        "file-sent",
        serde_json::json!({ "name": name, "devices": sent }),
    );
    Ok(sent)
}

/// MIME type from the file extension, for receivers that care (Android Downloads).
pub fn guess_mime(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("pdf") => "application/pdf",
        Some("txt") | Some("md") | Some("log") => "text/plain",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xls") => "application/vnd.ms-excel",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("apk") => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

/// The configured folder (`~` expanded), or the default (the Desktop) when empty.
pub fn resolve_dir(configured: &str, default: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let configured = configured.trim();
    if configured.is_empty() {
        return default();
    }
    if configured == "~" || configured.starts_with("~/") {
        let home = std::env::var_os("HOME")?;
        return Some(PathBuf::from(home).join(configured.trim_start_matches('~').trim_start_matches('/')));
    }
    Some(PathBuf::from(configured))
}

/// A peer-supplied name reduced to a plain file name: no folders, no hidden files.
pub fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() || c == ':' { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "file".to_string()
    } else {
        cleaned
    }
}

/// Writes the file without overwriting anything: "name.jpg", then "name (1).jpg", ...
pub fn save_unique(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = sanitize_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{}", ext)),
        _ => (name.clone(), String::new()),
    };
    for n in 0..1000 {
        let candidate = if n == 0 {
            dir.join(&name)
        } else {
            dir.join(format!("{} ({}){}", stem, n, ext))
        };
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many files with this name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_the_folder() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\x\\shot.png"), "shot.png");
        assert_eq!(sanitize_name(".hidden"), "hidden");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name("a\u{0}b.jpg"), "a_b.jpg");
    }

    #[test]
    fn existing_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("clipper-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = save_unique(&dir, "Screenshot.jpg", b"one").unwrap();
        let b = save_unique(&dir, "Screenshot.jpg", b"two").unwrap();
        assert_eq!(a.file_name().unwrap(), "Screenshot.jpg");
        assert_eq!(b.file_name().unwrap(), "Screenshot (1).jpg");
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mime_is_guessed_from_extension() {
        assert_eq!(guess_mime("Report.PDF"), "application/pdf");
        assert_eq!(guess_mime("Screenshot_1.jpg"), "image/jpeg");
        assert_eq!(guess_mime("noext"), "application/octet-stream");
    }

    #[test]
    fn folder_setting_is_resolved() {
        let desktop = || Some(PathBuf::from("/Users/me/Desktop"));
        assert_eq!(resolve_dir("", desktop), Some(PathBuf::from("/Users/me/Desktop")));
        assert_eq!(resolve_dir("/tmp/x", desktop), Some(PathBuf::from("/tmp/x")));
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(resolve_dir("~/Pictures", desktop), Some(home.join("Pictures")));
    }
}
