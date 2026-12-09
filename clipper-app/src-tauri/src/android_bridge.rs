//! Bridge between the Rust core and the native Android sync service (ClipperSyncService).
//!
//! The service keeps the process alive in the background and owns the Android clipboard:
//! Android only lets a focused app read it, so copies are captured natively and handed
//! to Rust here, and received content is written by the service even while the UI is closed.
//!
//! Transport: a Unix socket in the app's private data directory (only our UID can reach it),
//! carrying newline-delimited JSON:
//!   Rust -> service: {"t":"write","text":"..."} | {"t":"clear"}
//!                    | {"t":"image","path":"<png/jpeg file>","mime":"image/png"}
//!                    | {"t":"config","watch":true,"folder":"Pictures/Screenshots/","target":"clipboard","lang":"system","theme":"system"}
//!                    | {"t":"notice","text":"..."}
//!                    | {"t":"savefile","path":"<cache file>","name":"a.pdf","mime":"...","folder":"Clipper"}
//!   service -> Rust: {"t":"copy","text":"..."}
//!                    | {"t":"copyimage","data":"<base64>","force":true?} (force: shared by the user)
//!                    | {"t":"file","name":"a.pdf","mime":"...","data":"<base64>"} (shared file or new screenshot)
//!                    | {"t":"folders","list":["Pictures/Screenshots/", ...]} (photo folders)
//!                    | {"t":"network"} (networks changed: rebuild the swarm and redial)
//!                    | {"t":"sendpath","path":"<cache file>","name":"a.mp4","mime":"..."} (large shared file)
//!                    | {"t":"offerreply","id":"...","accept":true}
//!   Rust -> service (also): {"t":"offer","id":"...","name":"a.mp4","size":123,"from":"MacBook"}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::{mpsc, RwLock};
use tracing::{debug, error, info, warn};

use crate::clipboard::content::ImageData;
use crate::clipboard::{ClipContent, ClipboardChange, ClipboardMonitor};
use crate::storage::AppSettings;

pub const SOCKET_NAME: &str = "clipper.sock";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Message {
    Write { text: String },
    Clear,
    Image { path: String, mime: String },
    Copy { text: String },
    #[serde(rename = "copyimage")]
    CopyImage {
        data: String,
        /// Shared explicitly by the user: send even if it equals the last copy.
        #[serde(default)]
        force: bool,
    },
    Config {
        watch: bool,
        folder: String,
        #[serde(default)]
        target: crate::storage::ScreenshotTarget,
        #[serde(default)]
        lang: String,
        #[serde(default)]
        theme: String,
    },
    /// A short message the service shows as a toast (e.g. why a file was not sent).
    Notice { text: String },
    #[serde(rename = "savefile")]
    SaveFile { path: String, name: String, mime: String, folder: String },
    File {
        name: String,
        #[serde(default)]
        mime: Option<String>,
        data: String,
    },
    Folders { list: Vec<String> },
    /// The phone's networks changed (Wi-Fi connected, switched or lost).
    Network,
    /// A file the service copied into the app cache: send it, then delete it.
    #[serde(rename = "sendpath")]
    SendPath {
        path: String,
        name: String,
        #[serde(default)]
        mime: Option<String>,
    },
    /// Ask the user whether to accept a large incoming file.
    Offer { id: String, name: String, size: u64, from: String },
    /// The user's answer to an Offer.
    #[serde(rename = "offerreply")]
    OfferReply { id: String, accept: bool },
    /// Ask the service to launch the Android folder picker (SAF document tree).
    #[serde(rename = "pickfolder")]
    PickFolder,
    /// The folder URI chosen by the user (or None if cancelled).
    #[serde(rename = "folderpicked")]
    FolderPicked {
        #[serde(default)]
        uri: Option<String>,
    },
    /// Whether Android biometric hardware is enrolled and ready.
    Biometric { available: bool },
    /// Ask the service to launch Android BiometricPrompt.
    #[serde(rename = "biometricauth")]
    BiometricAuth { title: String, subtitle: String },
    /// Result of the Android BiometricPrompt authentication.
    #[serde(rename = "biometricresult")]
    BiometricResult {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
    },
}

/// Photo folders on the phone, as last reported by the service (for the settings UI).
static MEDIA_FOLDERS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Pending oneshot waiting for the user to pick a folder via SAF.
static FOLDER_PICKER: Mutex<Option<tokio::sync::oneshot::Sender<Option<String>>>> = Mutex::new(None);

/// Whether Android biometric authentication is available as reported by ClipperSyncService.
static BIOMETRIC_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Pending oneshot waiting for Android BiometricPrompt completion.
static BIOMETRIC_AUTH: Mutex<Option<tokio::sync::oneshot::Sender<std::result::Result<(), String>>>> =
    Mutex::new(None);

pub fn is_biometric_available() -> bool {
    BIOMETRIC_AVAILABLE.load(Ordering::SeqCst)
}

pub async fn authenticate_biometric(reason: &str) -> std::result::Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut guard = BIOMETRIC_AUTH.lock().unwrap();
        if let Some(prev) = guard.take() {
            let _ = prev.send(Err("Authentication cancelled".to_string()));
        }
        *guard = Some(tx);
    }
    if !send(Message::BiometricAuth {
        title: "Clipper".into(),
        subtitle: reason.into(),
    }) {
        *BIOMETRIC_AUTH.lock().unwrap() = None;
        return Err("Sync service is not connected".to_string());
    }
    rx.await
        .map_err(|_| "Biometric authentication was cancelled".to_string())?
}

pub async fn pick_folder() -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        *FOLDER_PICKER.lock().unwrap() = Some(tx);
    }
    if !send(Message::PickFolder) {
        *FOLDER_PICKER.lock().unwrap() = None;
        return Err("Sync service is not connected".to_string());
    }
    rx.await
        .map_err(|_| "Folder picker was cancelled".to_string())
}

pub fn media_folders() -> Vec<String> {
    MEDIA_FOLDERS.lock().unwrap().clone()
}

fn config_message(settings: &AppSettings) -> Message {
    Message::Config {
        watch: settings.send_new_screenshots,
        folder: settings.screenshots_folder.clone(),
        target: settings.screenshot_target,
        lang: settings.language.clone(),
        theme: settings.theme.clone(),
    }
}

/// Hands a received file to the service, which saves it into Downloads/<folder>.
/// The bytes go through a file in the app cache, not the socket.
pub fn save_file(name: &str, mime: &str, folder: &str, bytes: &[u8]) -> bool {
    if !is_connected() {
        return false;
    }
    let Ok(data_dir) = crate::storage::get_data_dir() else {
        return false;
    };
    let dir = data_dir.join("cache").join("incoming");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let path = dir.join(uuid::Uuid::new_v4().to_string());
    if let Err(e) = std::fs::write(&path, bytes) {
        error!("Android bridge: cannot stage received file: {}", e);
        return false;
    }
    save_staged(&path, name, mime, folder)
}

/// Hands a finished file in the app cache to the service, which moves it into
/// Downloads/<folder> and deletes the cache copy.
pub fn save_staged(path: &std::path::Path, name: &str, mime: &str, folder: &str) -> bool {
    is_connected()
        && send(Message::SaveFile {
            path: path.to_string_lossy().into_owned(),
            name: name.to_string(),
            mime: mime.to_string(),
            folder: folder.to_string(),
        })
}

/// Shows a notification asking whether to accept a large incoming file.
pub fn ask_offer(id: &str, name: &str, size: u64, from: &str) -> bool {
    send(Message::Offer {
        id: id.to_string(),
        name: name.to_string(),
        size,
        from: from.to_string(),
    })
}

/// Tells the service which folder to watch for new screenshots (after a settings change).
pub fn send_config(settings: &AppSettings) -> bool {
    let sent = send(config_message(settings));
    if !sent {
        warn!("Android sync service not connected; screenshot settings apply on reconnect");
    }
    sent
}

#[derive(Debug)]
struct Bridge {
    outgoing: mpsc::UnboundedSender<Message>,
    connected: AtomicBool,
}

static BRIDGE: OnceLock<Bridge> = OnceLock::new();

/// True while the native service is connected and can write the clipboard.
pub fn is_connected() -> bool {
    BRIDGE
        .get()
        .map(|b| b.connected.load(Ordering::SeqCst))
        .unwrap_or(false)
}

pub fn write_clipboard(text: &str) -> bool {
    send(Message::Write {
        text: text.to_string(),
    })
}

pub fn clear_clipboard() -> bool {
    send(Message::Clear)
}

/// Writes the image to a file in the app cache (shared with the service through
/// FileProvider) and asks the service to put it on the clipboard.
pub fn write_image(img: &ImageData) -> bool {
    if !is_connected() {
        return false;
    }
    let Ok(data_dir) = crate::storage::get_data_dir() else {
        return false;
    };
    let dir = data_dir.join("cache").join("clipper");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    // Keep only the current clipboard image on disk.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let ext = if img.mime == crate::clipboard::content::MIME_JPEG {
        "jpg"
    } else {
        "png"
    };
    let hash = crate::security::hash_bytes(&img.bytes);
    let path = dir.join(format!("clip-{}.{}", &hash[..12], ext));
    if let Err(e) = std::fs::write(&path, &img.bytes) {
        error!("Android bridge: cannot write image: {}", e);
        return false;
    }
    send(Message::Image {
        path: path.to_string_lossy().into_owned(),
        mime: img.mime.clone(),
    })
}

fn send(msg: Message) -> bool {
    match BRIDGE.get() {
        Some(b) if b.connected.load(Ordering::SeqCst) => b.outgoing.send(msg).is_ok(),
        _ => false,
    }
}

/// Start listening for the native service. Safe to call more than once.
pub async fn start(
    clipboard_tx: mpsc::Sender<ClipboardChange>,
    monitor: Arc<ClipboardMonitor>,
    settings: Arc<RwLock<AppSettings>>,
) {
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    if BRIDGE
        .set(Bridge {
            outgoing: out_tx,
            connected: AtomicBool::new(false),
        })
        .is_err()
    {
        debug!("Android bridge already started");
        return;
    }

    let path = match crate::storage::get_data_dir() {
        Ok(dir) => dir.join(SOCKET_NAME),
        Err(e) => {
            error!("Android bridge: no data dir: {}", e);
            return;
        }
    };
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            error!("Android bridge: cannot bind {:?}: {}", path, e);
            return;
        }
    };
    info!("Android bridge listening on {:?}", path);

    tokio::spawn(async move {
        let mut out_rx = out_rx;
        loop {
            let stream = match listener.accept().await {
                Ok((s, _)) => s,
                Err(e) => {
                    warn!("Android bridge accept failed: {}", e);
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    continue;
                }
            };
            info!("Android sync service connected");
            let bridge = BRIDGE.get().expect("bridge initialized");
            bridge.connected.store(true, Ordering::SeqCst);

            let (read_half, mut write_half) = stream.into_split();
            let mut lines = BufReader::new(read_half).lines();
            // A freshly started service does not know the screenshot settings yet.
            if let Ok(mut json) = serde_json::to_string(&config_message(&*settings.read().await)) {
                json.push('\n');
                let _ = write_half.write_all(json.as_bytes()).await;
            }
            loop {
                tokio::select! {
                    line = lines.next_line() => match line {
                        Ok(Some(line)) => handle_incoming(&line, &clipboard_tx, &monitor).await,
                        _ => break,
                    },
                    msg = out_rx.recv() => match msg {
                        Some(msg) => {
                            let mut json = match serde_json::to_string(&msg) {
                                Ok(j) => j,
                                Err(_) => continue,
                            };
                            json.push('\n');
                            if write_half.write_all(json.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                        None => return,
                    },
                }
            }
            bridge.connected.store(false, Ordering::SeqCst);
            if let Some(tx) = BIOMETRIC_AUTH.lock().unwrap().take() {
                let _ = tx.send(Err("Sync service disconnected".to_string()));
            }
            info!("Android sync service disconnected");
        }
    });
}

async fn handle_incoming(
    line: &str,
    clipboard_tx: &mpsc::Sender<ClipboardChange>,
    monitor: &ClipboardMonitor,
) {
    let mut force = false;
    let content = match serde_json::from_str::<Message>(line) {
        Ok(Message::SendPath { path, name, mime }) => {
            let path = std::path::PathBuf::from(path);
            let cache = crate::storage::get_data_dir().map(|d| d.join("cache")).ok();
            if !cache.is_some_and(|c| path.starts_with(c)) {
                warn!("Ignoring file outside the app cache: {:?}", path);
                return;
            }
            info!("Shared file from Android to send: {}", name);
            tokio::spawn(async move {
                if let Err(e) = crate::transfer::send_path(path, Some(name.clone()), mime, true).await {
                    warn!("Could not send {}: {}", name, e);
                    send(Message::Notice { text: e });
                }
            });
            return;
        }
        Ok(Message::OfferReply { id, accept }) => {
            crate::transfer::respond_offer(&id, accept);
            return;
        }
        Ok(Message::FolderPicked { uri }) => {
            if let Some(tx) = FOLDER_PICKER.lock().unwrap().take() {
                let _ = tx.send(uri);
            }
            return;
        }
        Ok(Message::Biometric { available }) => {
            BIOMETRIC_AVAILABLE.store(available, Ordering::SeqCst);
            return;
        }
        Ok(Message::BiometricResult { ok, error }) => {
            if let Some(tx) = BIOMETRIC_AUTH.lock().unwrap().take() {
                let res = if ok {
                    Ok(())
                } else {
                    Err(error.unwrap_or_else(|| "Biometric authentication failed".to_string()))
                };
                let _ = tx.send(res);
            }
            return;
        }
        Ok(Message::Network) => {
            info!("Android reports a network change");
            tokio::spawn(crate::refresh_network());
            return;
        }
        Ok(Message::Folders { list }) => {
            debug!("Android reported {} photo folders", list.len());
            *MEDIA_FOLDERS.lock().unwrap() = list;
            return;
        }
        Ok(Message::File { name, mime, data }) => {
            use base64::Engine;
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
                return;
            };
            info!("File from Android to send: {} ({} bytes)", name, bytes.len());
            // Sending encrypts per peer: keep it off the bridge loop.
            tokio::spawn(async move {
                if let Err(e) = crate::files::send_file(&name, mime.as_deref(), bytes).await {
                    warn!("Could not send {}: {}", name, e);
                    send(Message::Notice { text: e });
                }
            });
            return;
        }
        Ok(Message::Copy { text }) => {
            if text.is_empty() || text.len() > crate::network::MAX_CLIPBOARD_CONTENT_BYTES {
                return;
            }
            ClipContent::Text(text)
        }
        Ok(Message::CopyImage { data, force: shared }) => {
            force = shared;
            use base64::Engine;
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
                return;
            };
            if bytes.len() > crate::clipboard::content::MAX_IMAGE_BYTES {
                info!("Android image too large to sync: {} bytes", bytes.len());
                return;
            }
            match ImageData::from_encoded(bytes) {
                Some(img) => ClipContent::Image(img),
                None => {
                    info!("Android image format not supported (PNG/JPEG only)");
                    return;
                }
            }
        }
        _ => {
            debug!("Android bridge: ignoring message");
            return;
        }
    };
    let hash = content.hash();
    // Echo prevention: the service also notices copies we wrote ourselves.
    if !force && monitor.get_last_hash().await.as_deref() == Some(hash.as_str()) {
        return;
    }
    monitor.set_last_hash(hash.clone()).await;
    match &content {
        ClipContent::Text(t) => info!("Copy captured on Android ({} chars)", t.chars().count()),
        ClipContent::Image(img) => info!(
            "Image copy captured on Android ({}×{}, {} bytes)",
            img.width,
            img.height,
            img.bytes.len()
        ),
    }
    let change = ClipboardChange {
        content,
        content_hash: hash,
        is_local: true,
    };
    if clipboard_tx.send(change).await.is_err() {
        error!("Android bridge: clipboard channel closed");
    }
}
