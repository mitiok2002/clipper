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
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tracing::{debug, error, info, warn};

use crate::files;
use crate::network::file_protocol::{FileRequest, FileRequestHead, FileResponse, CHUNK_SIZE};
use crate::network::NetworkCommand;
use crate::sync_core;

/// Files from paired devices up to this size are accepted without asking.
pub const AUTO_ACCEPT_BYTES: u64 = 500 * 1024 * 1024;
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

#[derive(Debug, Clone, Serialize)]
struct Progress<'a> {
    id: &'a str,
    name: &'a str,
    device: &'a str,
    /// "send" or "receive".
    direction: &'a str,
    bytes: u64,
    total: u64,
    /// "active", "waiting" (peer offline or user not answered), "done", "failed".
    status: &'a str,
}

fn emit_progress(p: Progress) {
    sync_core::emit("transfer-progress", p);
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

/// Sends the file at `path` to every paired device. Returns how many devices it is
/// being sent to; delivery continues in the background. With `staged`, the file is a
/// temporary copy and is deleted once every device got it or was given up on.
pub async fn send_path(
    path: PathBuf,
    name: Option<String>,
    mime: Option<String>,
    staged: bool,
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
    let peers = state.paired_peers.read().await.clone();
    if peers.is_empty() {
        return Err("No paired devices".into());
    }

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

    loop {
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
                continue;
            }
            Err(e) => {
                debug!("Offer of {} to {} failed: {}", file.name, device, e);
                progress(0, "waiting");
                tokio::time::sleep(RETRY_DELAY).await;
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
            }
            ChunksOutcome::Failed(e) => {
                error!("Cannot send {} to {}: {}", file.name, device, e);
                let _ = request(
                    peer_id.clone(),
                    FileRequest {
                        head: FileRequestHead::Cancel { id: file.id.clone() },
                        payload: Vec::new(),
                    },
                )
                .await;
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
pub async fn send_bytes(name: &str, mime: Option<&str>, bytes: Vec<u8>) -> Result<usize, String> {
    let dir = staging_dir("outgoing")?;
    let path = dir.join(uuid::Uuid::new_v4().to_string());
    let p = path.clone();
    tokio::task::spawn_blocking(move || std::fs::write(&p, &bytes))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Cannot stage {}: {}", name, e))?;
    send_path(path, Some(name.to_string()), mime.map(str::to_string), true).await
}

/// A folder in the app's own cache for transfer files.
#[cfg_attr(desktop, allow(dead_code))]
fn staging_dir(sub: &str) -> Result<PathBuf, String> {
    let dir = crate::storage::get_data_dir()
        .map_err(|e| e.to_string())?
        .join("cache")
        .join(sub);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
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
    let part = part_dir.join(format!(".{}{}", id, PART_SUFFIX));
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
                a.path().desktop_dir().ok()
            })
        })
        .ok_or("no folder to save received files to")?;
        // Same folder as the final file, so finishing is a rename.
        Ok((dir.clone(), dir.to_string_lossy().into_owned()))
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
        if crate::android_bridge::save_staged(&t.part, &t.name, &t.mime, &t.dest) {
            Ok(format!("Download/{}", t.dest))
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
}
