//! Chunked file transfers between paired devices.
//!
//! Sender: hashes the file, offers it to each paired device, then sends 1 MB encrypted
//! chunks (a few in flight), each acknowledged. When the connection drops it waits for
//! the peer, offers again and resumes at the first chunk the receiver is missing.
//!
//! Receiver: writes chunks into a hidden temporary file next to the destination, checks
//! the SHA-256 once every chunk is in, then gives the file its real name. Files over
//! [`AUTO_ACCEPT_BYTES`] wait for the user to accept them.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tracing::{debug, error, info, warn};

use crate::files;
use crate::network::file_protocol::{FileRequest, FileRequestHead, FileResponse, CHUNK_SIZE};
use crate::network::NetworkCommand;
use crate::sync_core;

/// Files from paired devices up to this size are accepted without asking.
pub const AUTO_ACCEPT_BYTES: u64 = 500 * 1024 * 1024;
/// Returned when sending files with no explicit recipient and no paired peer is online.
pub const ERR_NO_ONLINE_DEVICES: &str = "No paired devices are online right now";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OnlinePeer {
    pub peer_id: String,
    pub device_name: String,
    #[serde(default)]
    pub connection_type: Option<crate::network::PeerConnectionType>,
}
/// Chunks in flight per peer. Each chunk costs a few round trips (stream setup,
/// flow-control windows), and phone Wi-Fi often has 50-100 ms of latency.
const WINDOW: usize = 16;
const RETRY_DELAY: Duration = Duration::from_secs(3);
/// The sender gives up on a peer after this long without any progress.
const GIVE_UP_AFTER: Duration = Duration::from_secs(30 * 60);
/// How long a large file waits for the receiver's user to accept it.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Unfinished incoming files are dropped after this long without a chunk.
const INCOMING_IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(300);
const PART_SUFFIX: &str = ".clipper-part";

fn chunk_count(size: u64, chunk_size: u32) -> u64 {
    size.div_ceil(chunk_size as u64).max(1)
}

fn chunk_len(size: u64, chunk_size: u32, index: u64) -> u64 {
    let start = index * chunk_size as u64;
    size.saturating_sub(start).min(chunk_size as u64)
}

/// Size and SHA-256 (hex) of a file, read in 1 MB pieces.
fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK_SIZE as usize];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex::encode(hasher.finalize())))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TransferProgress {
    pub id: String,
    pub name: String,
    pub device: String,
    pub direction: String,
    pub bytes: u64,
    pub total: u64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
struct Progress<'a> {
    id: &'a str,
    name: &'a str,
    device: &'a str,
    /// "send" or "receive".
    direction: &'a str,
    bytes: u64,
    total: u64,
    /// "active", "waiting" (peer offline or user not answered), "done", "failed", "cancelled".
    status: &'a str,
}

static ACTIVE_TRANSFERS: LazyLock<Mutex<HashMap<String, TransferProgress>>> = LazyLock::new(Default::default);
static CANCELLED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

fn is_cancelled(id: &str) -> bool {
    CANCELLED.lock().unwrap().contains_key(id)
}

pub fn active_transfers() -> Vec<TransferProgress> {
    let mut list: Vec<TransferProgress> = ACTIVE_TRANSFERS.lock().unwrap().values().cloned().collect();
    list.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.device.cmp(&b.device)));
    list
}

pub fn cancel_transfer(id: &str) -> bool {
    CANCELLED.lock().unwrap().insert(id.to_string(), Instant::now());
    let removed = INCOMING.lock().unwrap().remove(id);
    if let Some(t) = removed {
        info!("Cancelled incoming {} from {}", t.name, t.from_device);
        let _ = std::fs::remove_file(&t.part);
        emit_progress(Progress {
            id,
            name: &t.name,
            device: &t.from_device,
            direction: "receive",
            bytes: (t.count * t.chunk_size as u64).min(t.size),
            total: t.size,
            status: "cancelled",
        });
        return true;
    }
    ACTIVE_TRANSFERS
        .lock()
        .unwrap()
        .values()
        .any(|entry| entry.id == id)
}

fn emit_progress(p: Progress) {
    let owned = TransferProgress {
        id: p.id.to_string(),
        name: p.name.to_string(),
        device: p.device.to_string(),
        direction: p.direction.to_string(),
        bytes: p.bytes,
        total: p.total,
        status: p.status.to_string(),
    };
    let key = format!("{}:{}", owned.id, owned.device);
    {
        let mut active = ACTIVE_TRANSFERS.lock().unwrap();
        if owned.status == "active" || owned.status == "waiting" {
            active.insert(key, owned.clone());
        } else {
            active.remove(&key);
        }
    }
    sync_core::emit("transfer-progress", &owned);
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    crate::tray::on_transfer_progress();
    #[cfg(target_os = "android")]
    let _ = crate::android_bridge::send_transfer_progress(&owned);
}

/// Sends one request to a peer over the direct file protocol.
async fn request(peer_id: String, request: FileRequest) -> Result<FileResponse, String> {
    let tx = sync_core::state()
        .network_command_tx
        .read()
        .await
        .clone()
        .ok_or("Network is not running")?;
    let (reply, answer) = oneshot::channel();
    tx.send(NetworkCommand::SendFileRequest {
        peer_id,
        request,
        reply,
    })
    .await
    .map_err(|_| "Network is not running".to_string())?;
    answer.await.map_err(|_| "Network restarted".to_string())?
}

// ---------------------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
struct Outgoing {
    id: String,
    path: PathBuf,
    name: String,
    mime: String,
    size: u64,
    sha256: String,
    from_device: String,
}

/// Removes a staged copy when sending ends (or fails before it starts).
struct StagedFile(Option<PathBuf>);

impl Drop for StagedFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Returns paired devices that are currently online (in `ready_peers`), preserving paired order.
pub async fn online_paired_peers(state: &crate::state::AppState) -> Vec<OnlinePeer> {
    let ready = state.ready_peers.read().await.clone();
    let conn_types = state.peer_connection_types.read().await.clone();
    let paired = state.paired_peers.read().await;
    paired
        .iter()
        .filter(|p| ready.contains(&p.peer_id))
        .map(|p| OnlinePeer {
            peer_id: p.peer_id.clone(),
            device_name: p.device_name.clone(),
            connection_type: conn_types.get(&p.peer_id).copied(),
        })
        .collect()
}

/// Resolves which paired devices should receive a file transfer.
pub fn resolve_target_peers(
    paired: &[crate::storage::PairedPeer],
    ready: &std::collections::HashSet<String>,
    target_peer_ids: Option<&[String]>,
) -> Result<Vec<crate::storage::PairedPeer>, String> {
    if paired.is_empty() {
        return Err("No paired devices".into());
    }
    match target_peer_ids {
        Some(ids) => {
            let requested: std::collections::HashSet<&str> =
                ids.iter().map(String::as_str).collect();
            let mut seen = std::collections::HashSet::new();
            let selected: Vec<crate::storage::PairedPeer> = paired
                .iter()
                .filter(|p| {
                    requested.contains(p.peer_id.as_str()) && seen.insert(p.peer_id.as_str())
                })
                .cloned()
                .collect();
            if selected.is_empty() {
                return Err("No recipient devices selected".into());
            }
            Ok(selected)
        }
        None => {
            let online: Vec<crate::storage::PairedPeer> = paired
                .iter()
                .filter(|p| ready.contains(&p.peer_id))
                .cloned()
                .collect();
            if online.is_empty() {
                return Err(ERR_NO_ONLINE_DEVICES.into());
            }
            Ok(online)
        }
    }
}

/// Sends the file at `path` to selected (or all online) paired devices. Returns how many
/// devices it is being sent to; delivery continues in the background. With `staged`, the file
/// is a temporary copy and is deleted once every device got it or was given up on.
pub async fn send_path(
    path: PathBuf,
    name: Option<String>,
    mime: Option<String>,
    staged: bool,
    target_peer_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    let staged = StagedFile(staged.then(|| path.clone()));
    let state = sync_core::state();
    let identity = state
        .device_identity
        .read()
        .await
        .clone()
        .ok_or("Not ready yet: unlock the app first")?;
    if state.network_command_tx.read().await.is_none() {
        return Err("Network is not running".into());
    }
    let ready = state.ready_peers.read().await.clone();
    let paired = state.paired_peers.read().await.clone();
    let peers = resolve_target_peers(&paired, &ready, target_peer_ids.as_deref())?;

    let name = files::sanitize_name(&name.unwrap_or_else(|| {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into())
    }));
    let mime = mime
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| files::guess_mime(&name).to_string());
    let p = path.clone();
    let (size, sha256) = tokio::task::spawn_blocking(move || hash_file(&p))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Cannot read {}: {}", name, e))?;

    let file = Arc::new(Outgoing {
        id: uuid::Uuid::new_v4().to_string(),
        path,
        name: name.clone(),
        mime,
        size,
        sha256,
        from_device: identity.device_name.clone(),
    });
    let tasks: Vec<_> = peers
        .into_iter()
        .map(|peer| {
            tokio::spawn(send_to_peer(
                file.clone(),
                peer.peer_id,
                peer.device_name,
                peer.shared_secret,
            ))
        })
        .collect();
    let devices = tasks.len();
    tokio::spawn(async move {
        for task in tasks {
            let _ = task.await;
        }
        drop(staged);
    });

    info!("Sending {} ({} bytes) to {} device(s)", name, size, devices);
    sync_core::emit("file-sent", serde_json::json!({ "name": name, "devices": devices }));
    Ok(devices)
}

enum ChunksOutcome {
    Complete,
    Corrupt,
    Interrupted,
    Cancelled,
    Declined(String),
    Failed(String),
}

async fn send_to_peer(file: Arc<Outgoing>, peer_id: String, device: String, secret: Vec<u8>) {
    let total = chunk_count(file.size, CHUNK_SIZE);
    let mut last_progress = Instant::now();
    let mut confirm_started: Option<Instant> = None;
    let mut corrupt_retries = 0;
    let progress = |bytes: u64, status: &str| {
        emit_progress(Progress {
            id: &file.id,
            name: &file.name,
            device: &device,
            direction: "send",
            bytes,
            total: file.size,
            status,
        })
    };
    let cancel_on_peer = || {
        let peer_id = peer_id.clone();
        let id = file.id.clone();
        async move {
            let _ = request(
                peer_id,
                FileRequest {
                    head: FileRequestHead::Cancel { id },
                    payload: Vec::new(),
                },
            )
            .await;
        }
    };

    progress(0, "active");

    loop {
        if is_cancelled(&file.id) {
            info!("Cancelled sending {} to {}", file.name, device);
            cancel_on_peer().await;
            progress(0, "cancelled");
            return;
        }
        if last_progress.elapsed() > GIVE_UP_AFTER {
            warn!("Giving up sending {} to {}: no progress", file.name, device);
            progress(0, "failed");
            return;
        }
        let offer = FileRequest {
            head: FileRequestHead::Offer {
                id: file.id.clone(),
                name: file.name.clone(),
                mime: file.mime.clone(),
                size: file.size,
                sha256: file.sha256.clone(),
                chunk_size: CHUNK_SIZE,
                from_device: file.from_device.clone(),
            },
            payload: Vec::new(),
        };
        let next = match request(peer_id.clone(), offer).await {
            Ok(FileResponse::Accept { next }) => next.min(total),
            Ok(FileResponse::Complete) => {
                info!("{} delivered to {}", file.name, device);
                progress(file.size, "done");
                return;
            }
            Ok(FileResponse::Wait) => {
                let started = *confirm_started.get_or_insert_with(Instant::now);
                if started.elapsed() > CONFIRM_TIMEOUT {
                    info!("{} was not accepted on {} in time", file.name, device);
                    progress(0, "failed");
                    return;
                }
                last_progress = Instant::now();
                progress(0, "waiting");
                tokio::time::sleep(RETRY_DELAY).await;
                if is_cancelled(&file.id) {
                    info!("Cancelled sending {} to {}", file.name, device);
                    cancel_on_peer().await;
                    progress(0, "cancelled");
                    return;
                }
                continue;
            }
            Ok(FileResponse::Decline { reason }) => {
                info!("{} declined {}: {}", device, file.name, reason);
                progress(0, "failed");
                return;
            }
            Ok(other) => {
                debug!("Unexpected answer to offer from {}: {:?}", device, other);
                tokio::time::sleep(RETRY_DELAY).await;
                if is_cancelled(&file.id) {
                    info!("Cancelled sending {} to {}", file.name, device);
                    cancel_on_peer().await;
                    progress(0, "cancelled");
                    return;
                }
                continue;
            }
            Err(e) => {
                debug!("Offer of {} to {} failed: {}", file.name, device, e);
                progress(0, "waiting");
                tokio::time::sleep(RETRY_DELAY).await;
                if is_cancelled(&file.id) {
                    info!("Cancelled sending {} to {}", file.name, device);
                    cancel_on_peer().await;
                    progress(0, "cancelled");
                    return;
                }
                continue;
            }
        };

        match send_chunks(&file, &peer_id, &device, &secret, next, total, &mut last_progress).await {
            ChunksOutcome::Complete => {
                info!("{} delivered to {}", file.name, device);
                progress(file.size, "done");
                return;
            }
            ChunksOutcome::Corrupt => {
                corrupt_retries += 1;
                if corrupt_retries > 1 {
                    error!("{} arrived corrupted on {} twice; giving up", file.name, device);
                    progress(0, "failed");
                    return;
                }
                warn!("{} arrived corrupted on {}; sending again", file.name, device);
            }
            ChunksOutcome::Interrupted => {
                progress(0, "waiting");
                tokio::time::sleep(RETRY_DELAY).await;
                if is_cancelled(&file.id) {
                    info!("Cancelled sending {} to {}", file.name, device);
                    cancel_on_peer().await;
                    progress(0, "cancelled");
                    return;
                }
            }
            ChunksOutcome::Cancelled => {
                info!("Cancelled sending {} to {}", file.name, device);
                cancel_on_peer().await;
                progress(0, "cancelled");
                return;
            }
            ChunksOutcome::Declined(reason) => {
                info!("{} declined {}: {}", device, file.name, reason);
                progress(0, "failed");
                return;
            }
            ChunksOutcome::Failed(e) => {
                error!("Cannot send {} to {}: {}", file.name, device, e);
                cancel_on_peer().await;
                progress(0, "failed");
                return;
            }
        }
    }
}

fn read_chunk(path: &Path, size: u64, index: u64) -> io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(index * CHUNK_SIZE as u64))?;
    let mut buf = vec![0u8; chunk_len(size, CHUNK_SIZE, index) as usize];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

#[allow(clippy::too_many_arguments)]
async fn send_chunks(
    file: &Arc<Outgoing>,
    peer_id: &str,
    device: &str,
    secret: &[u8],
    next: u64,
    total: u64,
    last_progress: &mut Instant,
) -> ChunksOutcome {
    let mut index = next;
    let mut acked = next;
    let mut in_flight = FuturesUnordered::new();
    let mut last_emit = Instant::now() - PROGRESS_INTERVAL;
    loop {
        if is_cancelled(&file.id) {
            return ChunksOutcome::Cancelled;
        }
        while in_flight.len() < WINDOW && index < total {
            let (path, size, i) = (file.path.clone(), file.size, index);
            let data = match tokio::task::spawn_blocking(move || read_chunk(&path, size, i)).await {
                Ok(Ok(data)) => data,
                Ok(Err(e)) => return ChunksOutcome::Failed(format!("read error: {}", e)),
                Err(e) => return ChunksOutcome::Failed(e.to_string()),
            };
            let payload = match crate::security::encrypt_content(&data, secret) {
                Ok(p) => p,
                Err(e) => return ChunksOutcome::Failed(e.to_string()),
            };
            in_flight.push(request(
                peer_id.to_string(),
                FileRequest {
                    head: FileRequestHead::Chunk {
                        id: file.id.clone(),
                        index: i,
                    },
                    payload,
                },
            ));
            index += 1;
        }
        let Some(result) = in_flight.next().await else {
            // Every chunk was stored but no "complete" came back: ask again.
            return ChunksOutcome::Interrupted;
        };
        if is_cancelled(&file.id) {
            return ChunksOutcome::Cancelled;
        }
        match result {
            Ok(FileResponse::Stored) => {
                acked += 1;
                *last_progress = Instant::now();
                if last_emit.elapsed() >= PROGRESS_INTERVAL {
                    last_emit = Instant::now();
                    emit_progress(Progress {
                        id: &file.id,
                        name: &file.name,
                        device,
                        direction: "send",
                        bytes: (acked * CHUNK_SIZE as u64).min(file.size),
                        total: file.size,
                        status: "active",
                    });
                }
            }
            Ok(FileResponse::Complete) => return ChunksOutcome::Complete,
            Ok(FileResponse::Corrupt) => return ChunksOutcome::Corrupt,
            Ok(FileResponse::Decline { reason }) => return ChunksOutcome::Declined(reason),
            Ok(other) => {
                debug!("Chunk answer from {}: {:?}", device, other);
                return ChunksOutcome::Interrupted;
            }
            Err(e) => {
                debug!("Chunk to {} failed: {}", device, e);
                return ChunksOutcome::Interrupted;
            }
        }
    }
}

/// Stages bytes in a temporary file and sends it (screenshots, files from Android).
#[cfg_attr(desktop, allow(dead_code))]
pub async fn send_bytes(
    name: &str,
    mime: Option<&str>,
    bytes: Vec<u8>,
    target_peer_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    let dir = staging_dir("outgoing")?;
    let path = dir.join(uuid::Uuid::new_v4().to_string());
    let p = path.clone();
    tokio::task::spawn_blocking(move || std::fs::write(&p, &bytes))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Cannot stage {}: {}", name, e))?;
    send_path(
        path,
        Some(name.to_string()),
        mime.map(str::to_string),
        true,
        target_peer_ids,
    )
    .await
}

/// A folder in the app's own cache for transfer files.
fn staging_dir(sub: &str) -> Result<PathBuf, String> {
    let dir = crate::storage::get_data_dir()
        .map_err(|e| e.to_string())?
        .join("cache")
        .join(sub);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Best-effort removes leftover partial incoming transfers from app cache on startup.
pub fn cleanup_stale_cache() {
    if !INCOMING.lock().unwrap().is_empty() {
        return;
    }
    let Ok(data_dir) = crate::storage::get_data_dir() else {
        return;
    };
    let incoming_dir = data_dir.join("cache").join("incoming");
    let Ok(entries) = std::fs::read_dir(&incoming_dir) else {
        return;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(PART_SUFFIX))
            && std::fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    if removed > 0 {
        info!("Cleaned up {} stale incoming transfer file(s)", removed);
    }
}

// ---------------------------------------------------------------------------------------
// Receiving
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
struct Incoming {
    peer_id: String,
    from_device: String,
    name: String,
    #[cfg_attr(desktop, allow(dead_code))]
    mime: String,
    size: u64,
    sha256: String,
    chunk_size: u32,
    total: u64,
    part: PathBuf,
    /// Desktop: the folder the file is saved to. Android: the Downloads sub-folder name.
    dest: String,
    received: Vec<bool>,
    count: u64,
    last_activity: Instant,
    last_emit: Instant,
    /// None while waiting for the user to accept a large file.
    approved: Option<bool>,
}

impl Incoming {
    fn first_missing(&self) -> u64 {
        self.received
            .iter()
            .position(|r| !r)
            .map(|i| i as u64)
            .unwrap_or(self.total)
    }
}

static INCOMING: LazyLock<Mutex<HashMap<String, Incoming>>> = LazyLock::new(Default::default);
/// Recently finished transfers, so a repeated offer (lost "complete") is answered.
static COMPLETED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// A large file waiting for the user's answer.
#[derive(Debug, Clone, Serialize)]
pub struct PendingOffer {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub from_device: String,
}

pub fn pending_offers() -> Vec<PendingOffer> {
    INCOMING
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, t)| t.approved.is_none())
        .map(|(id, t)| PendingOffer {
            id: id.clone(),
            name: t.name.clone(),
            size: t.size,
            from_device: t.from_device.clone(),
        })
        .collect()
}

/// The user accepted or declined a large incoming file.
pub fn respond_offer(id: &str, accept: bool) -> bool {
    let cancel_info = {
        let mut incoming = INCOMING.lock().unwrap();
        let Some(t) = incoming.get_mut(id) else {
            return false;
        };
        if t.approved.is_some() {
            return false;
        }
        info!("{} {} from {}", if accept { "Accepted" } else { "Declined" }, t.name, t.from_device);
        t.approved = Some(accept);
        t.last_activity = Instant::now();
        if !accept {
            let _ = std::fs::remove_file(&t.part);
            Some((t.name.clone(), t.from_device.clone(), t.size))
        } else {
            None
        }
    };
    if let Some((name, device, total)) = cancel_info {
        emit_progress(Progress {
            id,
            name: &name,
            device: &device,
            direction: "receive",
            bytes: 0,
            total,
            status: "cancelled",
        });
    }
    true
}

fn prune() {
    let stale: Vec<PathBuf> = {
        let mut incoming = INCOMING.lock().unwrap();
        let ids: Vec<String> = incoming
            .iter()
            .filter(|(_, t)| t.last_activity.elapsed() > INCOMING_IDLE_LIMIT)
            .map(|(id, _)| id.clone())
            .collect();
        ids.iter()
            .filter_map(|id| incoming.remove(id))
            .map(|t| t.part)
            .collect()
    };
    for part in stale {
        info!("Dropping unfinished file {:?}", part);
        let _ = std::fs::remove_file(part);
    }
    COMPLETED
        .lock()
        .unwrap()
        .retain(|_, at| at.elapsed() < INCOMING_IDLE_LIMIT);
    CANCELLED
        .lock()
        .unwrap()
        .retain(|_, at| at.elapsed() < INCOMING_IDLE_LIMIT);
}

/// Answers one file request from a peer. Called by the network manager.
pub async fn handle_inbound(peer_id: String, request: FileRequest) -> FileResponse {
    let state = sync_core::state();
    let peer = state
        .paired_peers
        .read()
        .await
        .iter()
        .find(|p| p.peer_id == peer_id)
        .cloned();
    let Some(peer) = peer else {
        warn!("File request from unpaired peer {}", peer_id);
        return FileResponse::Decline {
            reason: "not paired".into(),
        };
    };
    match request.head {
        FileRequestHead::Offer {
            id,
            name,
            mime,
            size,
            sha256,
            chunk_size,
            from_device,
        } => {
            on_offer(peer_id, id, name, mime, size, sha256, chunk_size, from_device).await
        }
        FileRequestHead::Chunk { id, index } => {
            on_chunk(&peer_id, &peer.shared_secret, id, index, request.payload).await
        }
        FileRequestHead::Cancel { id } => {
            let removed = INCOMING.lock().unwrap().remove(&id);
            if let Some(t) = removed {
                info!("{} cancelled sending {}", t.from_device, t.name);
                let _ = std::fs::remove_file(&t.part);
                emit_progress(Progress {
                    id: &id,
                    name: &t.name,
                    device: &t.from_device,
                    direction: "receive",
                    bytes: (t.count * t.chunk_size as u64).min(t.size),
                    total: t.size,
                    status: "cancelled",
                });
            }
            FileResponse::Ok
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn on_offer(
    peer_id: String,
    id: String,
    name: String,
    mime: String,
    size: u64,
    sha256: String,
    chunk_size: u32,
    from_device: String,
) -> FileResponse {
    prune();
    if COMPLETED.lock().unwrap().contains_key(&id) {
        return FileResponse::Complete;
    }
    if is_cancelled(&id) {
        return FileResponse::Decline {
            reason: "cancelled".into(),
        };
    }
    {
        let mut incoming = INCOMING.lock().unwrap();
        if let Some(t) = incoming.get_mut(&id) {
            if t.peer_id != peer_id {
                return FileResponse::Decline {
                    reason: "unknown transfer".into(),
                };
            }
            t.last_activity = Instant::now();
            return match t.approved {
                None => FileResponse::Wait,
                Some(false) => {
                    incoming.remove(&id);
                    FileResponse::Decline {
                        reason: "declined by the user".into(),
                    }
                }
                Some(true) => FileResponse::Accept {
                    next: t.first_missing(),
                },
            };
        }
    }

    if chunk_size == 0 || chunk_size > CHUNK_SIZE || sha256.len() != 64 {
        return FileResponse::Decline {
            reason: "unsupported offer".into(),
        };
    }
    let (accept, configured) = {
        let s = sync_core::state().settings.read().await;
        (s.accept_files, s.received_files_dir.clone())
    };
    if !accept {
        info!("Declining {} from {}: receiving files is off", name, from_device);
        return FileResponse::Decline {
            reason: "receiving files is off".into(),
        };
    }

    let name = files::sanitize_name(&name);
    let (part_dir, dest) = match part_location(&configured) {
        Ok(loc) => loc,
        Err(e) => {
            error!("No folder for received files: {}", e);
            return FileResponse::Decline { reason: e };
        }
    };
    let part = part_dir.join(format!("{}{}", id, PART_SUFFIX));
    let p = part.clone();
    let created = tokio::task::spawn_blocking(move || -> io::Result<()> {
        std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")))?;
        let file = std::fs::File::create(&p)?;
        file.set_len(size)
    })
    .await;
    if let Err(e) = created.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())) {
        error!("Cannot prepare {} from {}: {}", name, from_device, e);
        return FileResponse::Decline {
            reason: format!("cannot store the file: {}", e),
        };
    }

    let needs_confirm = size > AUTO_ACCEPT_BYTES;
    let total = chunk_count(size, chunk_size);
    info!(
        "Receiving {} ({} bytes) from {}{}",
        name,
        size,
        from_device,
        if needs_confirm { ", waiting for the user" } else { "" }
    );
    let offer = PendingOffer {
        id: id.clone(),
        name: name.clone(),
        size,
        from_device: from_device.clone(),
    };
    INCOMING.lock().unwrap().insert(
        id,
        Incoming {
            peer_id,
            from_device,
            name,
            mime,
            size,
            sha256,
            chunk_size,
            total,
            part,
            dest,
            received: vec![false; total as usize],
            count: 0,
            last_activity: Instant::now(),
            last_emit: Instant::now() - PROGRESS_INTERVAL,
            approved: (!needs_confirm).then_some(true),
        },
    );
    if needs_confirm {
        ask_user(offer);
        FileResponse::Wait
    } else {
        emit_progress(Progress {
            id: &offer.id,
            name: &offer.name,
            device: &offer.from_device,
            direction: "receive",
            bytes: 0,
            total: offer.size,
            status: "active",
        });
        FileResponse::Accept { next: 0 }
    }
}

/// Where the temporary file goes, and the destination recorded for finishing.
fn part_location(configured: &str) -> Result<(PathBuf, String), String> {
    #[cfg(desktop)]
    {
        let dir = files::resolve_dir(configured, || {
            sync_core::app().and_then(|a| {
                use tauri::Manager;
                a.path().download_dir().ok()
            })
        })
        .ok_or("no folder to save received files to")?;
        // Stage partial bytes in local app cache (outside iCloud / user folders)
        // and move atomically to `dir` when complete.
        Ok((staging_dir("incoming")?, dir.to_string_lossy().into_owned()))
    }
    #[cfg(mobile)]
    {
        Ok((staging_dir("incoming")?, configured.to_string()))
    }
}

fn ask_user(offer: PendingOffer) {
    sync_core::emit("file-offer", &offer);
    #[cfg(desktop)]
    if let Some(app) = sync_core::app() {
        crate::show_main_window(app);
    }
    #[cfg(target_os = "android")]
    crate::android_bridge::ask_offer(&offer.id, &offer.name, offer.size, &offer.from_device);
}

async fn on_chunk(peer_id: &str, secret: &[u8], id: String, index: u64, payload: Vec<u8>) -> FileResponse {
    if is_cancelled(&id) {
        return FileResponse::Decline {
            reason: "cancelled".into(),
        };
    }
    let (part, offset, expected) = {
        let incoming = INCOMING.lock().unwrap();
        let Some(t) = incoming.get(&id) else {
            return FileResponse::Unknown;
        };
        if t.peer_id != peer_id || t.approved != Some(true) || index >= t.total {
            return FileResponse::Unknown;
        }
        if t.received[index as usize] {
            return FileResponse::Stored;
        }
        (
            t.part.clone(),
            index * t.chunk_size as u64,
            chunk_len(t.size, t.chunk_size, index),
        )
    };
    let data = match crate::security::decrypt_content(&payload, secret) {
        Ok(d) if d.len() as u64 == expected => d,
        Ok(_) | Err(_) => {
            warn!("Bad chunk {} of {}", index, id);
            return FileResponse::Unknown;
        }
    };
    let p = part.clone();
    let written = tokio::task::spawn_blocking(move || -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new().write(true).open(&p)?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&data)
    })
    .await;
    if let Err(e) = written.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())) {
        error!("Cannot write chunk {} of {}: {}", index, id, e);
        return FileResponse::Unknown;
    }

    let finished = {
        let mut incoming = INCOMING.lock().unwrap();
        let Some(t) = incoming.get_mut(&id) else {
            return FileResponse::Unknown;
        };
        if !t.received[index as usize] {
            t.received[index as usize] = true;
            t.count += 1;
        }
        t.last_activity = Instant::now();
        if t.count == t.total {
            incoming.remove(&id)
        } else {
            if t.last_emit.elapsed() >= PROGRESS_INTERVAL {
                t.last_emit = Instant::now();
                emit_progress(Progress {
                    id: &id,
                    name: &t.name,
                    device: &t.from_device,
                    direction: "receive",
                    bytes: (t.count * t.chunk_size as u64).min(t.size),
                    total: t.size,
                    status: "active",
                });
            }
            None
        }
    };
    match finished {
        Some(t) => finish(id, t).await,
        None => FileResponse::Stored,
    }
}

async fn finish(id: String, t: Incoming) -> FileResponse {
    let part = t.part.clone();
    let hashed = tokio::task::spawn_blocking(move || hash_file(&part)).await;
    let ok = matches!(&hashed, Ok(Ok((size, sha))) if *size == t.size && *sha == t.sha256);
    if !ok {
        warn!("{} from {} failed the checksum; dropping it", t.name, t.from_device);
        let _ = std::fs::remove_file(&t.part);
        return FileResponse::Corrupt;
    }
    COMPLETED.lock().unwrap().insert(id.clone(), Instant::now());

    let saved_path = save_finished(&t).await;
    match &saved_path {
        Ok(path) => info!("Saved {} from {} to {}", t.name, t.from_device, path),
        Err(e) => error!("Could not save {} from {}: {}", t.name, t.from_device, e),
    }
    emit_progress(Progress {
        id: &id,
        name: &t.name,
        device: &t.from_device,
        direction: "receive",
        bytes: t.size,
        total: t.size,
        status: if saved_path.is_ok() { "done" } else { "failed" },
    });
    if let Ok(path) = saved_path {
        let name = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| t.name.clone());
        sync_core::emit(
            "file-received",
            serde_json::json!({ "name": name, "path": path, "from": t.from_device }),
        );
        #[cfg(desktop)]
        if let Some(app) = sync_core::app() {
            crate::drop_window::show_received_file(
                app,
                name.clone(),
                path.clone(),
                t.from_device.clone(),
                t.size,
            );
        }
    }
    // The sender is told the file arrived even if saving failed here: resending won't help.
    FileResponse::Complete
}

async fn save_finished(t: &Incoming) -> Result<String, String> {
    #[cfg(desktop)]
    {
        let (part, dir, name) = (t.part.clone(), PathBuf::from(&t.dest), t.name.clone());
        tokio::task::spawn_blocking(move || files::move_unique(&part, &dir, &name))
            .await
            .map_err(|e| e.to_string())?
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }
    #[cfg(target_os = "android")]
    {
        if crate::android_bridge::save_staged(&t.part, &t.name, &t.mime, &t.dest, &t.from_device) {
            Ok(crate::android_bridge::resolve_display_dir(&t.dest))
        } else {
            let _ = std::fs::remove_file(&t.part);
            Err("sync service not connected".into())
        }
    }
    #[cfg(target_os = "ios")]
    {
        let _ = std::fs::remove_file(&t.part);
        Err("saving files is not supported on iOS".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_cover_the_file() {
        assert_eq!(chunk_count(0, 10), 1);
        assert_eq!(chunk_count(10, 10), 1);
        assert_eq!(chunk_count(11, 10), 2);
        assert_eq!(chunk_len(25, 10, 0), 10);
        assert_eq!(chunk_len(25, 10, 2), 5);
        assert_eq!(chunk_len(0, 10, 0), 0);
    }

    #[test]
    fn file_hash_matches_bytes() {
        let path = std::env::temp_dir().join(format!("clipper-hash-{}", std::process::id()));
        let bytes = vec![7u8; 3 * CHUNK_SIZE as usize + 5];
        std::fs::write(&path, &bytes).unwrap();
        let (size, sha) = hash_file(&path).unwrap();
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(sha, crate::security::hash_bytes(&bytes));
        assert_eq!(read_chunk(&path, size, 3).unwrap(), vec![7u8; 5]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn active_transfers_tracks_and_sorts() {
        let id_b = format!("test-active-b-{}", std::process::id());
        let id_a = format!("test-active-a-{}", std::process::id());
        emit_progress(Progress {
            id: &id_b,
            name: "b.bin",
            device: "Phone",
            direction: "send",
            bytes: 10,
            total: 100,
            status: "active",
        });
        emit_progress(Progress {
            id: &id_a,
            name: "a.bin",
            device: "Mac",
            direction: "receive",
            bytes: 0,
            total: 50,
            status: "waiting",
        });

        let snapshot: Vec<_> = active_transfers()
            .into_iter()
            .filter(|t| t.id == id_a || t.id == id_b)
            .collect();
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot[0].id, id_a);
        assert_eq!(snapshot[1].id, id_b);

        emit_progress(Progress {
            id: &id_a,
            name: "a.bin",
            device: "Mac",
            direction: "receive",
            bytes: 50,
            total: 50,
            status: "done",
        });
        emit_progress(Progress {
            id: &id_b,
            name: "b.bin",
            device: "Phone",
            direction: "send",
            bytes: 0,
            total: 100,
            status: "failed",
        });

        let after: Vec<_> = active_transfers()
            .into_iter()
            .filter(|t| t.id == id_a || t.id == id_b)
            .collect();
        assert!(after.is_empty());
    }

    #[test]
    fn cancel_transfer_handles_incoming_outgoing_and_unknown() {
        let pid = std::process::id();
        let incoming_id = format!("test-cancel-in-{}", pid);
        let outgoing_id = format!("test-cancel-out-{}", pid);
        let unknown_id = format!("test-cancel-unknown-{}", pid);

        let part = std::env::temp_dir().join(format!("clipper-cancel-{}.part", pid));
        std::fs::write(&part, b"partial").unwrap();
        INCOMING.lock().unwrap().insert(
            incoming_id.clone(),
            Incoming {
                peer_id: "peer-1".into(),
                from_device: "MacBook".into(),
                name: "archive.zip".into(),
                mime: "application/zip".into(),
                size: 2048,
                sha256: "0".repeat(64),
                chunk_size: 1024,
                total: 2,
                part: part.clone(),
                dest: "Clipper".into(),
                received: vec![true, false],
                count: 1,
                last_activity: Instant::now(),
                last_emit: Instant::now(),
                approved: Some(true),
            },
        );
        emit_progress(Progress {
            id: &incoming_id,
            name: "archive.zip",
            device: "MacBook",
            direction: "receive",
            bytes: 1024,
            total: 2048,
            status: "active",
        });

        assert!(cancel_transfer(&incoming_id));
        assert!(is_cancelled(&incoming_id));
        assert!(!part.exists());
        assert!(!INCOMING.lock().unwrap().contains_key(&incoming_id));
        assert!(!active_transfers().iter().any(|t| t.id == incoming_id));

        emit_progress(Progress {
            id: &outgoing_id,
            name: "video.mp4",
            device: "Phone",
            direction: "send",
            bytes: 512,
            total: 4096,
            status: "active",
        });
        assert!(cancel_transfer(&outgoing_id));
        assert!(is_cancelled(&outgoing_id));

        assert!(!cancel_transfer(&unknown_id));
        assert!(is_cancelled(&unknown_id));

        // Clean up global maps for test isolation
        emit_progress(Progress {
            id: &outgoing_id,
            name: "video.mp4",
            device: "Phone",
            direction: "send",
            bytes: 0,
            total: 4096,
            status: "cancelled",
        });
        let mut cancelled = CANCELLED.lock().unwrap();
        cancelled.remove(&incoming_id);
        cancelled.remove(&outgoing_id);
        cancelled.remove(&unknown_id);
    }

    fn make_paired_peer(id: &str, name: &str) -> crate::storage::PairedPeer {
        crate::storage::PairedPeer {
            peer_id: id.to_string(),
            device_name: name.to_string(),
            shared_secret: vec![1, 2, 3, 4],
            paired_at: chrono::Utc::now(),
            last_seen: None,
            last_known_addresses: Vec::new(),
        }
    }

    #[test]
    fn resolve_target_peers_errors_without_paired_devices() {
        let ready = std::collections::HashSet::from(["p1".to_string()]);
        assert_eq!(
            resolve_target_peers(&[], &ready, None).unwrap_err(),
            "No paired devices"
        );
        assert_eq!(
            resolve_target_peers(&[], &ready, Some(&["p1".to_string()])).unwrap_err(),
            "No paired devices"
        );
    }

    #[test]
    fn resolve_target_peers_errors_when_no_paired_peers_are_ready() {
        let paired = vec![make_paired_peer("p1", "Mac"), make_paired_peer("p2", "Phone")];
        let ready = std::collections::HashSet::from(["unpaired".to_string()]);
        assert_eq!(
            resolve_target_peers(&paired, &ready, None).unwrap_err(),
            ERR_NO_ONLINE_DEVICES
        );
    }

    #[test]
    fn resolve_target_peers_filters_to_ready_peers_when_target_is_none() {
        let paired2 = vec![make_paired_peer("p1", "Mac"), make_paired_peer("p2", "Phone")];
        let ready1 = std::collections::HashSet::from(["p2".to_string()]);
        let res1 = resolve_target_peers(&paired2, &ready1, None).unwrap();
        assert_eq!(res1.iter().map(|p| p.peer_id.as_str()).collect::<Vec<_>>(), vec!["p2"]);

        let paired3 = vec![
            make_paired_peer("p1", "Mac"),
            make_paired_peer("p2", "Phone"),
            make_paired_peer("p3", "Tablet"),
        ];
        let ready2 = std::collections::HashSet::from(["p1".to_string(), "p3".to_string()]);
        let res2 = resolve_target_peers(&paired3, &ready2, None).unwrap();
        assert_eq!(
            res2.iter().map(|p| p.peer_id.as_str()).collect::<Vec<_>>(),
            vec!["p1", "p3"]
        );
    }

    #[test]
    fn resolve_target_peers_explicit_selection_deduplicates_and_rejects_unpaired() {
        let paired = vec![
            make_paired_peer("p1", "Mac"),
            make_paired_peer("p2", "Phone"),
            make_paired_peer("p3", "Tablet"),
        ];
        let ready = std::collections::HashSet::new();
        let ids = vec![
            "p3".to_string(),
            "unknown-peer".to_string(),
            "p1".to_string(),
            "p3".to_string(),
        ];
        let res = resolve_target_peers(&paired, &ready, Some(&ids)).unwrap();
        assert_eq!(
            res.iter().map(|p| p.peer_id.as_str()).collect::<Vec<_>>(),
            vec!["p1", "p3"]
        );
    }

    #[test]
    fn resolve_target_peers_explicit_empty_or_unknown_returns_error() {
        let paired = vec![make_paired_peer("p1", "Mac")];
        let ready = std::collections::HashSet::from(["p1".to_string()]);
        assert_eq!(
            resolve_target_peers(&paired, &ready, Some(&[])).unwrap_err(),
            "No recipient devices selected"
        );
        assert_eq!(
            resolve_target_peers(&paired, &ready, Some(&["stranger".to_string()])).unwrap_err(),
            "No recipient devices selected"
        );
    }
}
