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
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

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
        #[serde(default = "default_true")]
        island: bool,
    },
    /// A short message the service shows as a toast (e.g. why a file was not sent).
    Notice { text: String },
    #[serde(rename = "savefile")]
    SaveFile {
        path: String,
        name: String,
        mime: String,
        folder: String,
        #[serde(default)]
        from: String,
    },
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
        #[serde(default, rename = "peerIds")]
        peer_ids: Option<Vec<String>>,
    },
    /// Currently online paired peers pushed to the Android service for share-sheet recipient selection.
    #[serde(rename = "onlinepeers")]
    OnlinePeers {
        peers: Vec<crate::transfer::OnlinePeer>,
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
    /// Whether the Accessibility Service is enabled and whether the APK was sideloaded.
    Accessibility {
        enabled: bool,
        #[serde(default)]
        sideloaded: bool,
    },
    /// Ask the service to open Android Accessibility settings for our service.
    #[serde(rename = "openaccessibility")]
    OpenAccessibility,
    /// Ask the service to open Android App Info settings (for Allow restricted settings).
    #[serde(rename = "openappinfo")]
    OpenAppInfo,
    /// Real Downloads relative path reported by the service on connect.
    #[serde(rename = "defaultfolder")]
    DefaultFolder { path: String },
    /// User tapped Cancel on a transfer progress notification.
    #[serde(rename = "canceltransfer")]
    CancelTransfer { id: String },
    /// File transfer progress pushed to the Android service for notification updates.
    #[serde(rename = "progress")]
    TransferProgress {
        id: String,
        name: String,
        device: String,
        direction: String,
        bytes: u64,
        total: u64,
        status: String,
    },
    /// Ask the service to fetch an HTTPS update manifest (latest.json).
    #[serde(rename = "checkupdate")]
    CheckUpdate { url: String },
    /// Result of fetching the update manifest.
    #[serde(rename = "updateresult")]
    UpdateResult {
        ok: bool,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    /// Ask the service to download, verify SHA-256, and install an APK update.
    #[serde(rename = "installupdate")]
    InstallUpdate {
        url: String,
        sha256: String,
        version: String,
    },
    /// Progress update emitted by UpdateInstaller.kt during APK download/verify/install.
    #[serde(rename = "updateprogress")]
    UpdateProgress {
        phase: String,
        #[serde(rename = "downloadedBytes")]
        downloaded_bytes: u64,
        #[serde(default, rename = "totalBytes")]
        total_bytes: Option<u64>,
    },
    /// Result of downloading/launching the APK update installer.
    #[serde(rename = "updateinstallresult")]
    UpdateInstallResult {
        ok: bool,
        #[serde(default)]
        started: bool,
        #[serde(default, rename = "needsInstallPermission")]
        needs_install_permission: bool,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    /// Show a high-priority heads-up notification for an incoming pairing request.
    #[serde(rename = "pairingrequest")]
    PairingRequest {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "deviceName")]
        device_name: String,
    },
    /// Cancel a previously posted pairing request notification.
    #[serde(rename = "pairingcancel")]
    PairingCancel {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
}

/// Real Downloads relative path reported by ClipperSyncService on connect.
static DEFAULT_DOWNLOADS_DIR: LazyLock<Mutex<Option<String>>> = LazyLock::new(Default::default);

pub fn default_downloads_dir() -> String {
    DEFAULT_DOWNLOADS_DIR
        .lock()
        .unwrap()
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Download/Clipper".to_string())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn resolve_display_dir(configured: &str) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return default_downloads_dir();
    }
    if trimmed.starts_with("content://") {
        if let Some((_, after_tree)) = trimmed.split_once("/tree/") {
            let before_query = after_tree.split('?').next().unwrap_or("");
            let decoded = percent_decode(before_query);
            let after_colon = decoded
                .split_once(':')
                .map(|(_, rest)| rest)
                .unwrap_or(&decoded)
                .trim_matches('/');
            if !after_colon.is_empty() {
                return after_colon.to_string();
            }
        }
        return "Internal Storage".to_string();
    }
    let s = trimmed.trim_matches('/');
    let lower = s.to_ascii_lowercase();
    let stripped = if lower.starts_with("downloads/") {
        &s["downloads/".len()..]
    } else if lower.starts_with("download/") {
        &s["download/".len()..]
    } else {
        s
    };
    let cleaned = stripped.trim_start_matches('/');
    if cleaned.is_empty() {
        return default_downloads_dir();
    }
    let default_dir = default_downloads_dir();
    let root = default_dir
        .split('/')
        .next()
        .filter(|r| !r.is_empty())
        .unwrap_or("Download");
    format!("{}/{}", root, cleaned)
}

pub fn send_transfer_progress(p: &crate::transfer::TransferProgress) -> bool {
    send(Message::TransferProgress {
        id: p.id.clone(),
        name: p.name.clone(),
        device: p.device.clone(),
        direction: p.direction.clone(),
        bytes: p.bytes,
        total: p.total,
        status: p.status.clone(),
    })
}

pub async fn send_online_peers_from_state(state: &crate::state::AppState) {
    let peers = crate::transfer::online_paired_peers(state).await;
    let _ = send(Message::OnlinePeers { peers });
}

/// Photo folders on the phone, as last reported by the service (for the settings UI).
static MEDIA_FOLDERS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Pending oneshot waiting for the user to pick a folder via SAF.
static FOLDER_PICKER: Mutex<Option<tokio::sync::oneshot::Sender<Option<String>>>> = Mutex::new(None);

/// Whether Android biometric authentication is available as reported by ClipperSyncService.
static BIOMETRIC_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Whether ClipperSyncService has reported accessibility status at least once.
static ACCESSIBILITY_KNOWN: AtomicBool = AtomicBool::new(false);

/// Whether the Accessibility Service is enabled as reported by ClipperSyncService.
static ACCESSIBILITY_ENABLED: AtomicBool = AtomicBool::new(false);

/// Whether the app was sideloaded (not installed from Play Store) on Android 13+.
static ACCESSIBILITY_SIDELOADED: AtomicBool = AtomicBool::new(false);

/// Pending oneshot waiting for Android BiometricPrompt completion.
static BIOMETRIC_AUTH: Mutex<Option<tokio::sync::oneshot::Sender<std::result::Result<(), String>>>> =
    Mutex::new(None);

/// Pending oneshot waiting for Android HTTPS manifest fetch.
static UPDATE_CHECK: Mutex<Option<tokio::sync::oneshot::Sender<std::result::Result<String, String>>>> =
    Mutex::new(None);

/// Pending oneshot waiting for Android APK download + installer launch.
static UPDATE_INSTALL: Mutex<
    Option<tokio::sync::oneshot::Sender<std::result::Result<crate::updater::InstallUpdateResult, String>>>,
> = Mutex::new(None);

pub fn is_biometric_available() -> bool {
    BIOMETRIC_AVAILABLE.load(Ordering::SeqCst)
}

pub fn accessibility_status() -> Option<(bool, bool)> {
    if !ACCESSIBILITY_KNOWN.load(Ordering::SeqCst) {
        return None;
    }
    Some((
        ACCESSIBILITY_ENABLED.load(Ordering::SeqCst),
        ACCESSIBILITY_SIDELOADED.load(Ordering::SeqCst),
    ))
}

#[cfg(target_os = "android")]
pub fn supports_live_updates() -> bool {
    extern "C" {
        fn __system_property_get(
            name: *const std::ffi::c_char,
            value: *mut std::ffi::c_char,
        ) -> std::ffi::c_int;
    }
    let mut buf = [0u8; 92];
    let len = unsafe {
        __system_property_get(
            b"ro.build.version.sdk\0".as_ptr() as *const std::ffi::c_char,
            buf.as_mut_ptr() as *mut std::ffi::c_char,
        )
    };
    if len <= 0 {
        return false;
    }
    std::str::from_utf8(&buf[..len as usize])
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .is_some_and(|sdk| sdk >= 36)
}

pub fn open_accessibility_settings() -> bool {
    send(Message::OpenAccessibility)
}

pub fn open_app_info() -> bool {
    send(Message::OpenAppInfo)
}

pub async fn fetch_update_manifest(url: &str) -> std::result::Result<String, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut guard = UPDATE_CHECK.lock().unwrap();
        if let Some(prev) = guard.take() {
            let _ = prev.send(Err("Superseded by a newer update check".to_string()));
        }
        *guard = Some(tx);
    }
    if !send(Message::CheckUpdate {
        url: url.to_string(),
    }) {
        *UPDATE_CHECK.lock().unwrap() = None;
        return Err("Sync service is not connected".to_string());
    }
    match tokio::time::timeout(std::time::Duration::from_secs(25), rx).await {
        Ok(Ok(res)) => res,
        Ok(Err(_)) => Err("Update check was cancelled".to_string()),
        Err(_) => {
            *UPDATE_CHECK.lock().unwrap() = None;
            Err("Timed out checking for updates".to_string())
        }
    }
}

pub async fn install_android_update(
    _app: &tauri::AppHandle,
    url: &str,
    sha256: &str,
    version: &str,
) -> std::result::Result<crate::updater::InstallUpdateResult, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut guard = UPDATE_INSTALL.lock().unwrap();
        if let Some(prev) = guard.take() {
            let _ = prev.send(Err("Superseded by a newer update installation".to_string()));
        }
        *guard = Some(tx);
    }
    if !send(Message::InstallUpdate {
        url: url.to_string(),
        sha256: sha256.to_string(),
        version: version.to_string(),
    }) {
        *UPDATE_INSTALL.lock().unwrap() = None;
        return Err("Sync service is not connected".to_string());
    }
    match tokio::time::timeout(std::time::Duration::from_secs(600), rx).await {
        Ok(Ok(res)) => res,
        Ok(Err(_)) => Err("Update installation was cancelled".to_string()),
        Err(_) => {
            *UPDATE_INSTALL.lock().unwrap() = None;
            Err("Timed out downloading update".to_string())
        }
    }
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

fn default_true() -> bool {
    true
}

fn config_message(settings: &AppSettings) -> Message {
    Message::Config {
        watch: settings.send_new_screenshots,
        folder: settings.screenshots_folder.clone(),
        target: settings.screenshot_target,
        lang: settings.language.clone(),
        theme: settings.theme.clone(),
        island: settings.drop_window_enabled,
    }
}

/// Hands a received file to the service, which saves it into Downloads/<folder>.
/// The bytes go through a file in the app cache, not the socket.
pub fn save_file(name: &str, mime: &str, folder: &str, from: &str, bytes: &[u8]) -> bool {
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
    save_staged(&path, name, mime, folder, from)
}

/// Hands a finished file in the app cache to the service, which moves it into
/// Downloads/<folder> and deletes the cache copy.
pub fn save_staged(path: &std::path::Path, name: &str, mime: &str, folder: &str, from: &str) -> bool {
    is_connected()
        && send(Message::SaveFile {
            path: path.to_string_lossy().into_owned(),
            name: name.to_string(),
            mime: mime.to_string(),
            folder: folder.to_string(),
            from: from.to_string(),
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

/// Shows a high-priority heads-up notification for an incoming pairing request.
pub fn notify_pairing_request(session_id: &str, device_name: &str) -> bool {
    send(Message::PairingRequest {
        session_id: session_id.to_string(),
        device_name: device_name.to_string(),
    })
}

/// Dismisses a previously posted pairing request notification.
pub fn cancel_pairing_notification(session_id: &str) -> bool {
    send(Message::PairingCancel {
        session_id: session_id.to_string(),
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
            let online_peers = Message::OnlinePeers {
                peers: crate::transfer::online_paired_peers(crate::sync_core::state()).await,
            };
            if let Ok(mut json) = serde_json::to_string(&online_peers) {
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
            if let Some(tx) = UPDATE_CHECK.lock().unwrap().take() {
                let _ = tx.send(Err("Sync service disconnected".to_string()));
            }
            if let Some(tx) = UPDATE_INSTALL.lock().unwrap().take() {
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
        Ok(Message::SendPath {
            path,
            name,
            mime,
            peer_ids,
        }) => {
            let path = std::path::PathBuf::from(path);
            let cache = crate::storage::get_data_dir().map(|d| d.join("cache")).ok();
            if !cache.is_some_and(|c| path.starts_with(c)) {
                warn!("Ignoring file outside the app cache: {:?}", path);
                return;
            }
            info!("Shared file from Android to send: {}", name);
            tokio::spawn(async move {
                if let Err(e) =
                    crate::transfer::send_path(path, Some(name.clone()), mime, true, peer_ids).await
                {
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
        Ok(Message::DefaultFolder { path }) => {
            let trimmed = path.trim().trim_matches('/').to_string();
            debug!("Android reported default downloads dir: {}", trimmed);
            *DEFAULT_DOWNLOADS_DIR.lock().unwrap() = (!trimmed.is_empty()).then_some(trimmed);
            return;
        }
        Ok(Message::CancelTransfer { id }) => {
            info!("Android requested cancel for transfer {}", id);
            crate::transfer::cancel_transfer(&id);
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
        Ok(Message::Accessibility {
            enabled,
            sideloaded,
        }) => {
            ACCESSIBILITY_ENABLED.store(enabled, Ordering::SeqCst);
            ACCESSIBILITY_SIDELOADED.store(sideloaded, Ordering::SeqCst);
            ACCESSIBILITY_KNOWN.store(true, Ordering::SeqCst);
            crate::sync_core::emit(
                "accessibility-status",
                serde_json::json!({
                    "applicable": true,
                    "enabled": enabled,
                    "sideloaded": sideloaded,
                }),
            );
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
        Ok(Message::UpdateResult { ok, body, error }) => {
            if let Some(tx) = UPDATE_CHECK.lock().unwrap().take() {
                let res = if ok {
                    body.ok_or_else(|| "Empty update manifest response".to_string())
                } else {
                    Err(error.unwrap_or_else(|| "Failed to fetch update manifest".to_string()))
                };
                let _ = tx.send(res);
            }
            return;
        }
        Ok(Message::UpdateProgress {
            phase,
            downloaded_bytes,
            total_bytes,
        }) => {
            crate::sync_core::emit(
                "update-progress",
                crate::updater::UpdateProgressPayload {
                    phase,
                    downloaded_bytes,
                    total_bytes,
                },
            );
            return;
        }
        Ok(Message::UpdateInstallResult {
            ok,
            started,
            needs_install_permission,
            message,
            error,
        }) => {
            if let Some(tx) = UPDATE_INSTALL.lock().unwrap().take() {
                let res = if ok {
                    Ok(crate::updater::InstallUpdateResult {
                        started,
                        needs_install_permission,
                        message,
                    })
                } else {
                    Err(error.unwrap_or_else(|| "Failed to install update".to_string()))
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
                if let Err(e) = crate::files::send_file(&name, mime.as_deref(), bytes, None).await {
                    if e == crate::transfer::ERR_NO_ONLINE_DEVICES {
                        debug!("Skipping {} ({})", name, e);
                    } else {
                        warn!("Could not send {}: {}", name, e);
                        send(Message::Notice { text: e });
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_display_dir_handles_defaults_prefixes_and_saf_uris() {
        assert_eq!(resolve_display_dir(""), "Download/Clipper");
        assert_eq!(resolve_display_dir("   "), "Download/Clipper");
        assert_eq!(resolve_display_dir("Work"), "Download/Work");
        assert_eq!(resolve_display_dir("/Work/"), "Download/Work");
        assert_eq!(resolve_display_dir("Download/Work"), "Download/Work");
        assert_eq!(resolve_display_dir("downloads/Photos"), "Download/Photos");
        assert_eq!(
            resolve_display_dir(
                "content://com.android.externalstorage.documents/tree/primary%3ADownload%2FClipper"
            ),
            "Download/Clipper"
        );
        assert_eq!(
            resolve_display_dir(
                "content://com.android.externalstorage.documents/tree/primary%3ADownload?extra=1"
            ),
            "Download"
        );
        assert_eq!(
            resolve_display_dir(
                "content://com.android.externalstorage.documents/tree/primary%3A"
            ),
            "Internal Storage"
        );
        assert_eq!(
            resolve_display_dir("content://com.android.providers.downloads.documents/other"),
            "Internal Storage"
        );
    }
}
