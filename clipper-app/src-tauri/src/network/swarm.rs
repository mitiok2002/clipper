use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use chrono::Utc;
use data_encoding::BASE32_NOPAD;
use futures::StreamExt;
use iroh::{
    address_lookup::{MemoryLookup, UserData},
    endpoint::{presets, Connection, PathEvent, RecvStream, SendStream},
    protocol::{AcceptError, ProtocolHandler, Router},
    Endpoint, EndpointId, RelayMode, SecretKey, TransportAddr,
};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use rand::Rng;
use tokio::sync::{mpsc, oneshot, RwLock};
use tracing::{debug, error, info, warn};

use super::events::{
    ConnectedPeer, DiscoveredPeer, NetworkEvent, NetworkStatus, PeerConnectionType,
};
use super::file_protocol::{
    read_file_request, read_file_response, write_file_request, write_file_response, FileRequest,
    FileResponse, FILE_ALPN,
};
use super::protocol::{
    ClipboardMessage, DeviceAnnounceMessage, InviteJoinRequest, InviteJoinResponse, PairingConfirm,
    PairingMessage, ProtocolMessage, SyncMessage, MAX_FRAME_BYTES,
};

pub const SYNC_ALPN: &[u8] = b"/clipper/sync/1";
pub const PAIR_ALPN: &[u8] = b"/clipper/pair/1";
pub const INVITE_ALPN: &[u8] = b"/clipper/invite/1";

const INVITE_PREFIX: &str = "CLP1-";
const INVITE_TTL: Duration = Duration::from_secs(15 * 60);
const DIAL_TIMEOUT: Duration = Duration::from_secs(20);
const INVITE_TIMEOUT: Duration = Duration::from_secs(30);
const PAIR_REPLY_TIMEOUT: Duration = Duration::from_secs(90);

/// Returns true iff `s` parses as a valid iroh `EndpointId` (rejects legacy libp2p IDs).
pub fn is_valid_endpoint_id(s: &str) -> bool {
    EndpointId::from_str(s).is_ok()
}

/// Classifies an iroh remote transport address into `Lan`, `P2p`, or `Relay`.
pub fn classify_transport_addr(addr: &TransportAddr) -> PeerConnectionType {
    match addr {
        TransportAddr::Relay(_) => PeerConnectionType::Relay,
        TransportAddr::Ip(sa) => {
            if is_lan_ip(sa.ip()) {
                PeerConnectionType::Lan
            } else {
                PeerConnectionType::P2p
            }
        }
        _ => PeerConnectionType::P2p,
    }
}

fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                v4.is_private() || v4.is_link_local() || v4.is_loopback()
            } else {
                v6.is_loopback()
                    || v6.is_unicast_link_local()
                    || (v6.segments()[0] & 0xfe00 == 0xfc00)
            }
        }
    }
}

/// Encodes a host `EndpointId` (32 bytes) and one-time invite token (16 bytes) as `"CLP1-..."`.
pub fn encode_invite_code(host_id: EndpointId, token: [u8; 16]) -> String {
    let mut raw = Vec::with_capacity(48);
    raw.extend_from_slice(host_id.as_bytes());
    raw.extend_from_slice(&token);
    format!("{INVITE_PREFIX}{}", BASE32_NOPAD.encode(&raw))
}

/// Decodes a `"CLP1-..."` invite code (ignoring whitespace and letter case).
pub fn decode_invite_code(code: &str) -> Result<(EndpointId, [u8; 16]), String> {
    let normalized: String = code
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    let body = normalized
        .strip_prefix(INVITE_PREFIX)
        .ok_or_else(|| "INVITE_INVALID_PREFIX".to_string())?;
    let raw = BASE32_NOPAD
        .decode(body.as_bytes())
        .map_err(|_| "INVITE_CORRUPTED".to_string())?;
    if raw.len() != 48 {
        return Err("INVITE_CORRUPTED".to_string());
    }
    let id_bytes: [u8; 32] = raw[..32]
        .try_into()
        .map_err(|_| "INVITE_CORRUPTED".to_string())?;
    let host_id = EndpointId::from_bytes(&id_bytes)
        .map_err(|_| "INVITE_CORRUPTED".to_string())?;
    let token: [u8; 16] = raw[32..48]
        .try_into()
        .map_err(|_| "INVITE_CORRUPTED".to_string())?;
    Ok((host_id, token))
}

/// Resolver for iroh's relay and address-lookup hosts: DNS-over-HTTPS to Cloudflare, Google and
/// Quad9 only. Avoids ISP/router plain-DNS poisoning and avoids reading Android system DNS config.
pub fn dns_resolver() -> iroh::dns::DnsResolver {
    use iroh::dns::{DnsResolver, NameserverConfig};
    let servers = [
        "1.1.1.1",
        "8.8.8.8",
        "9.9.9.9",
        "1.0.0.1",
        "8.8.4.4",
        "149.112.112.112",
    ];
    DnsResolver::builder()
        .add_nameserver_configs(
            servers
                .iter()
                .map(|ip| NameserverConfig::https(ip.parse().unwrap())),
        )
        .disable_fallback()
        .build()
}

fn truncate_user_data(name: &str) -> Option<UserData> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut end = trimmed.len().min(UserData::MAX_LENGTH);
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    UserData::from_str(&trimmed[..end]).ok()
}

#[derive(Debug)]
pub enum NetworkCommand {
    StartListening,
    StopListening,
    /// Tear down the router and end the manager task.
    Shutdown,
    SendPairingRequest {
        peer_id: String,
        message: Vec<u8>,
    },
    /// Send a pairing challenge (PIN) as a response to an incoming pairing request.
    SendPairingChallenge {
        peer_id: String,
        session_id: String,
        pin: String,
        device_name: String,
        public_key: Vec<u8>,
    },
    /// Reject a pairing request.
    RejectPairing {
        peer_id: String,
        session_id: String,
    },
    /// Cancel a pending incoming pairing session and close any cached pairing connection.
    CancelPairing {
        peer_id: String,
        session_id: String,
    },
    /// Send pairing confirmation (after PIN verification on initiator side).
    SendPairingConfirm {
        peer_id: String,
        session_id: String,
        success: bool,
        device_name: String,
    },
    SendClipboard {
        peer_id: String,
        message: ClipboardMessage,
    },
    GetPeers,
    /// Send one file-transfer request directly to a peer and report its answer.
    SendFileRequest {
        peer_id: String,
        request: FileRequest,
        reply: oneshot::Sender<Result<FileResponse, String>>,
    },
    /// Notify iroh that the device's networks changed and redial paired peers.
    RefreshNetwork,
    /// Force reconnection to paired peers not currently connected.
    ReconnectPeers {
        paired_peer_addresses: Vec<(String, Vec<String>)>,
    },
    /// Re-emit PeerDiscovered event for a specific peer (used after unpairing).
    #[allow(dead_code)]
    RefreshPeer {
        peer_id: String,
    },
    /// Update announced device name and broadcast to connected peers.
    AnnounceDeviceName {
        device_name: String,
    },
    /// Request sync from a specific peer (hash-first protocol).
    RequestSync {
        peer_id: String,
    },
    /// Request full content for a specific hash (after receiving HashListResponse).
    RequestContent {
        peer_id: String,
        hash: String,
    },
    /// Send hash list response to a peer who requested sync.
    SendHashListResponse {
        peer_id: String,
        hashes: Vec<super::protocol::MessageHash>,
    },
    /// Send content response to a peer who requested a specific message.
    SendContentResponse {
        peer_id: String,
        message: ClipboardMessage,
    },
    /// Authorize a newly paired peer for SYNC_ALPN / FILE_ALPN and initiate connection.
    AddTrustedPeer {
        peer_id: String,
    },
    /// Revoke trust for an unpaired peer and immediately drop any active connections.
    RemoveTrustedPeer {
        peer_id: String,
    },
    /// Generate a single-use internet invite code (`CLP1-...`).
    CreatePairingInvite {
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// Dial a host endpoint on `INVITE_ALPN` and exchange pairing credentials.
    JoinPairingInvite {
        host_id: EndpointId,
        token: [u8; 16],
        device_name: String,
        public_key: Vec<u8>,
        reply: oneshot::Sender<Result<InviteJoinResponse, String>>,
    },
}

const PRIORITY_MAX_CLIPBOARD_BYTES: usize = 16 * 1024;

fn is_priority_msg(msg: &ProtocolMessage) -> bool {
    match msg {
        ProtocolMessage::DeviceAnnounce(_)
        | ProtocolMessage::Heartbeat(_)
        | ProtocolMessage::Pairing(_)
        | ProtocolMessage::Sync(SyncMessage::Request { .. })
        | ProtocolMessage::Sync(SyncMessage::HashListResponse { .. })
        | ProtocolMessage::Sync(SyncMessage::ContentRequest { .. }) => true,
        ProtocolMessage::Clipboard(m)
        | ProtocolMessage::Sync(SyncMessage::ContentResponse { message: m }) => {
            m.content_type.is_none()
                && m.file_name.is_none()
                && m.encrypted_content.len() <= PRIORITY_MAX_CLIPBOARD_BYTES
        }
    }
}

struct ActivePeer {
    conn_id: u64,
    conn: Connection,
    ctl_tx: mpsc::UnboundedSender<ProtocolMessage>,
    bulk_tx: mpsc::UnboundedSender<ProtocolMessage>,
}

#[derive(Clone)]
struct Inner {
    endpoint: Endpoint,
    memory: MemoryLookup,
    event_tx: mpsc::Sender<NetworkEvent>,
    trusted_peers: Arc<RwLock<HashSet<EndpointId>>>,
    active_peers: Arc<Mutex<HashMap<EndpointId, Vec<ActivePeer>>>>,
    file_conns: Arc<Mutex<HashMap<EndpointId, Connection>>>,
    pair_conns: Arc<Mutex<HashMap<EndpointId, Connection>>>,
    pending_pair_replies: Arc<Mutex<HashMap<String, (EndpointId, oneshot::Sender<ProtocolMessage>)>>>,
    discovered_peers: Arc<RwLock<HashMap<EndpointId, DiscoveredPeer>>>,
    invites: Arc<Mutex<HashMap<[u8; 16], Instant>>>,
    dialing: Arc<Mutex<HashSet<EndpointId>>>,
    device_name: Arc<RwLock<String>>,
    next_conn: Arc<AtomicU64>,
}

impl Inner {
    async fn is_trusted(&self, peer: &EndpointId) -> bool {
        self.trusted_peers.read().await.contains(peer)
    }

    fn selected_connection_type(conn: &Connection) -> Option<PeerConnectionType> {
        conn.paths()
            .iter()
            .find(|p| p.is_selected())
            .map(|p| classify_transport_addr(p.remote_addr()))
    }

    fn has_open_peer(&self, peer: &EndpointId) -> bool {
        self.active_peers
            .lock()
            .unwrap()
            .get(peer)
            .is_some_and(|conns| conns.iter().any(|p| p.conn.close_reason().is_none()))
    }

    fn send_to_peer(&self, peer: &EndpointId, msg: ProtocolMessage) -> bool {
        let priority = is_priority_msg(&msg);
        let tx = self.active_peers.lock().unwrap().get(peer).and_then(|conns| {
            conns
                .iter()
                .rev()
                .find(|p| p.conn.close_reason().is_none())
                .or_else(|| conns.last())
                .map(|p| {
                    if priority {
                        p.ctl_tx.clone()
                    } else {
                        p.bulk_tx.clone()
                    }
                })
        });
        if let Some(tx) = tx {
            tx.send(msg).is_ok()
        } else {
            false
        }
    }

    fn broadcast_msg(&self, msg: &ProtocolMessage) -> usize {
        let priority = is_priority_msg(msg);
        let txs: Vec<mpsc::UnboundedSender<ProtocolMessage>> = self
            .active_peers
            .lock()
            .unwrap()
            .values()
            .filter_map(|conns| {
                conns
                    .iter()
                    .rev()
                    .find(|p| p.conn.close_reason().is_none())
                    .or_else(|| conns.last())
                    .map(|p| {
                        if priority {
                            p.ctl_tx.clone()
                        } else {
                            p.bulk_tx.clone()
                        }
                    })
            })
            .collect();
        let mut count = 0;
        for tx in txs {
            if tx.send(msg.clone()).is_ok() {
                count += 1;
            }
        }
        count
    }

    async fn drop_peer(&self, peer: EndpointId) {
        let active = self.active_peers.lock().unwrap().remove(&peer);
        if let Some(conns) = active {
            let had_any = !conns.is_empty();
            for p in conns {
                p.conn.close(2u32.into(), b"unpaired");
            }
            if had_any {
                let _ = self
                    .event_tx
                    .send(NetworkEvent::PeerNotReady {
                        peer_id: peer.to_string(),
                    })
                    .await;
                let _ = self
                    .event_tx
                    .send(NetworkEvent::PeerDisconnected(peer.to_string()))
                    .await;
            }
        }
        if let Some(conn) = self.file_conns.lock().unwrap().remove(&peer) {
            conn.close(2u32.into(), b"unpaired");
        }
        if let Some(conn) = self.pair_conns.lock().unwrap().remove(&peer) {
            conn.close(2u32.into(), b"unpaired");
        }
        self.pending_pair_replies
            .lock()
            .unwrap()
            .retain(|_, (id, _)| *id != peer);
    }

    fn spawn_dial_sync(&self, peer: EndpointId) {
        self.spawn_dial_sync_inner(peer, false);
    }

    fn spawn_dial_sync_force(&self, peer: EndpointId) {
        self.spawn_dial_sync_inner(peer, true);
    }

    fn spawn_dial_sync_inner(&self, peer: EndpointId, force: bool) {
        if !force && self.has_open_peer(&peer) {
            return;
        }
        if !self.dialing.lock().unwrap().insert(peer) {
            return;
        }
        let inner = self.clone();
        tokio::spawn(async move {
            let res = inner.dial_sync(peer, force).await;
            inner.dialing.lock().unwrap().remove(&peer);
            if let Err(e) = res {
                debug!("Sync dial to {} failed: {}", peer.fmt_short(), e);
                let state = crate::sync_core::state();
                if let Ok(prev) = state.pending_dials.fetch_update(
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                    |n| (n > 0).then_some(n - 1),
                ) {
                    if prev == 1 {
                        state.dials_complete_notify.notify_waiters();
                    }
                }
            }
        });
    }

    async fn dial_sync(&self, peer: EndpointId, force: bool) -> Result<(), String> {
        if !self.is_trusted(&peer).await {
            return Err("peer not paired".into());
        }
        if !force && self.has_open_peer(&peer) {
            return Ok(());
        }
        let conn = tokio::time::timeout(DIAL_TIMEOUT, self.endpoint.connect(peer, SYNC_ALPN))
            .await
            .map_err(|_| "timeout".to_string())?
            .map_err(|e| e.to_string())?;
        // Re-check trust after handshake completes in case peer was removed while dialing
        if !self.is_trusted(&peer).await {
            conn.close(1u32.into(), b"not paired");
            return Err("peer removed during dial".into());
        }
        let (send, recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
        self.run_sync_peer(peer, conn, send, recv).await;
        Ok(())
    }

    async fn handle_sync_incoming(&self, conn: Connection) {
        let remote = conn.remote_id();
        if !self.is_trusted(&remote).await {
            warn!("Rejected unpaired sync connection from {}", remote.fmt_short());
            conn.close(1u32.into(), b"not paired");
            return;
        }
        let (send, recv) = match conn.accept_bi().await {
            Ok(s) => s,
            Err(e) => {
                debug!("Sync accept_bi failed for {}: {}", remote.fmt_short(), e);
                return;
            }
        };
        self.run_sync_peer(remote, conn, send, recv).await;
    }

    async fn run_sync_peer(
        &self,
        peer: EndpointId,
        conn: Connection,
        mut send: SendStream,
        mut recv: RecvStream,
    ) {
        let conn_id = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let peer_str = peer.to_string();
        let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<ProtocolMessage>();
        let (bulk_tx, mut bulk_rx) = mpsc::unbounded_channel::<ProtocolMessage>();

        let (was_empty, initial_type) = {
            let mut peers = self.active_peers.lock().unwrap();
            let list = peers.entry(peer).or_default();
            list.retain(|p| p.conn.close_reason().is_none());
            let was_empty = list.is_empty();
            list.push(ActivePeer {
                conn_id,
                conn: conn.clone(),
                ctl_tx: ctl_tx.clone(),
                bulk_tx,
            });
            (was_empty, Self::selected_connection_type(&conn))
        };

        if was_empty {
            let device_name = self
                .discovered_peers
                .read()
                .await
                .get(&peer)
                .and_then(|p| p.device_name.clone())
                .unwrap_or_else(|| "Unknown".to_string());

            let _ = self
                .event_tx
                .send(NetworkEvent::PeerConnected(ConnectedPeer {
                    peer_id: peer_str.clone(),
                    device_name,
                    connected_at: Utc::now(),
                }))
                .await;
        }
        let _ = self
            .event_tx
            .send(NetworkEvent::PeerReady {
                peer_id: peer_str.clone(),
            })
            .await;

        if let Some(conn_type) = initial_type {
            let _ = self
                .event_tx
                .send(NetworkEvent::PeerConnectionTypeChanged {
                    peer_id: peer_str.clone(),
                    connection_type: conn_type,
                })
                .await;
        }

        // Send our current device name on stream open (works across relay/internet too)
        let local_name = self.device_name.read().await.clone();
        let _ = ctl_tx.send(ProtocolMessage::DeviceAnnounce(DeviceAnnounceMessage {
            peer_id: self.endpoint.id().to_string(),
            device_name: local_name,
            timestamp: Utc::now(),
        }));

        // Writer task (control/small messages strictly ahead of bulk payloads)
        let writer = tokio::spawn(async move {
            loop {
                let msg = tokio::select! {
                    biased;
                    m = ctl_rx.recv() => m,
                    m = bulk_rx.recv() => m,
                };
                let Some(msg) = msg else {
                    break;
                };
                let bytes = match msg.to_bytes() {
                    Ok(b) => b,
                    Err(e) => {
                        warn!("Failed to serialize sync message: {}", e);
                        continue;
                    }
                };
                if write_json_frame(&mut send, &bytes).await.is_err() {
                    break;
                }
            }
            let _ = send.finish();
        });

        // Path watcher task
        let path_watcher = {
            let inner = self.clone();
            let conn_for_paths = conn.clone();
            let peer_str_for_paths = peer_str.clone();
            tokio::spawn(async move {
                let mut last_type = initial_type;
                let mut events = conn_for_paths.path_events();
                while let Some(ev) = events.next().await {
                    let next_type = match ev {
                        PathEvent::Selected { remote_addr, .. } => {
                            Some(classify_transport_addr(&remote_addr))
                        }
                        PathEvent::Lagged { .. } => Self::selected_connection_type(&conn_for_paths),
                        _ => None,
                    };
                    if let Some(t) = next_type {
                        let (still_present, is_newest) = {
                            let peers = inner.active_peers.lock().unwrap();
                            match peers.get(&peer) {
                                Some(list) => (
                                    list.iter().any(|p| p.conn_id == conn_id),
                                    list.last().is_some_and(|p| p.conn_id == conn_id),
                                ),
                                None => (false, false),
                            }
                        };
                        if !still_present {
                            break;
                        }
                        if is_newest && last_type != Some(t) {
                            last_type = Some(t);
                            let _ = inner
                                .event_tx
                                .send(NetworkEvent::PeerConnectionTypeChanged {
                                    peer_id: peer_str_for_paths.clone(),
                                    connection_type: t,
                                })
                                .await;
                        }
                    }
                }
            })
        };

        // Reader loop
        loop {
            let frame = match read_json_frame(&mut recv).await {
                Ok(f) => f,
                Err(e) => {
                    debug!("Sync stream closed for {}: {}", peer.fmt_short(), e);
                    break;
                }
            };
            if !self.is_trusted(&peer).await {
                warn!("Closing sync stream for removed peer {}", peer.fmt_short());
                break;
            }
            match ProtocolMessage::from_bytes(&frame) {
                Ok(ProtocolMessage::Clipboard(clipboard_msg)) => {
                    let _ = self
                        .event_tx
                        .send(NetworkEvent::ClipboardReceived(clipboard_msg))
                        .await;
                }
                Ok(ProtocolMessage::DeviceAnnounce(announce_msg)) => {
                    // Use authenticated QUIC peer identity rather than untrusted body field
                    let _ = self
                        .event_tx
                        .send(NetworkEvent::PeerNameUpdated {
                            peer_id: peer_str.clone(),
                            device_name: announce_msg.device_name.clone(),
                        })
                        .await;
                    let mut discovered = self.discovered_peers.write().await;
                    if let Some(entry) = discovered.get_mut(&peer) {
                        if entry.device_name.as_deref() != Some(announce_msg.device_name.as_str()) {
                            entry.device_name = Some(announce_msg.device_name);
                            let _ = self
                                .event_tx
                                .send(NetworkEvent::PeerDiscovered(entry.clone()))
                                .await;
                        }
                    }
                }
                Ok(ProtocolMessage::Sync(sync_msg)) => match sync_msg {
                    SyncMessage::Request { .. } => {
                        let _ = self
                            .event_tx
                            .send(NetworkEvent::SyncRequestReceived {
                                peer_id: peer_str.clone(),
                            })
                            .await;
                    }
                    SyncMessage::ContentRequest { hash } => {
                        let _ = self
                            .event_tx
                            .send(NetworkEvent::SyncContentRequestReceived {
                                peer_id: peer_str.clone(),
                                hash,
                            })
                            .await;
                    }
                    SyncMessage::HashListResponse { hashes } => {
                        let _ = self
                            .event_tx
                            .send(NetworkEvent::SyncHashListReceived {
                                peer_id: peer_str.clone(),
                                hashes,
                            })
                            .await;
                    }
                    SyncMessage::ContentResponse { message } => {
                        let _ = self
                            .event_tx
                            .send(NetworkEvent::SyncContentReceived {
                                peer_id: peer_str.clone(),
                                message,
                            })
                            .await;
                    }
                },
                Ok(other) => {
                    debug!("Ignoring unexpected message on sync stream: {:?}", other);
                }
                Err(e) => {
                    warn!("Failed to parse sync frame from {}: {}", peer.fmt_short(), e);
                }
            }
        }

        writer.abort();
        path_watcher.abort();
        conn.close(0u32.into(), b"bye");

        let remaining_type = {
            let mut peers = self.active_peers.lock().unwrap();
            if let Some(list) = peers.get_mut(&peer) {
                list.retain(|p| p.conn_id != conn_id);
                if list.is_empty() {
                    peers.remove(&peer);
                    None
                } else {
                    let newest = list
                        .iter()
                        .rev()
                        .find(|p| p.conn.close_reason().is_none())
                        .or_else(|| list.last());
                    Some(newest.and_then(|p| Self::selected_connection_type(&p.conn)))
                }
            } else {
                return;
            }
        };
        match remaining_type {
            None => {
                let _ = self
                    .event_tx
                    .send(NetworkEvent::PeerNotReady {
                        peer_id: peer_str.clone(),
                    })
                    .await;
                let _ = self
                    .event_tx
                    .send(NetworkEvent::PeerDisconnected(peer_str))
                    .await;
            }
            Some(Some(conn_type)) => {
                let _ = self
                    .event_tx
                    .send(NetworkEvent::PeerConnectionTypeChanged {
                        peer_id: peer_str,
                        connection_type: conn_type,
                    })
                    .await;
            }
            Some(None) => {}
        }
    }

    // ------------------------------------------------------------------ PAIR_ALPN

    async fn get_or_dial_pair_conn(&self, peer: EndpointId) -> Result<Connection, String> {
        let existing = self
            .pair_conns
            .lock()
            .unwrap()
            .get(&peer)
            .filter(|c| c.close_reason().is_none())
            .cloned();
        if let Some(conn) = existing {
            return Ok(conn);
        }
        let conn = tokio::time::timeout(DIAL_TIMEOUT, self.endpoint.connect(peer, PAIR_ALPN))
            .await
            .map_err(|_| {
                warn!("Pair dial to {} timed out", peer.fmt_short());
                "PAIR_TIMEOUT".to_string()
            })?
            .map_err(|e| {
                warn!("Pair dial to {} failed: {}", peer.fmt_short(), e);
                "PAIR_UNREACHABLE".to_string()
            })?;
        self.pair_conns.lock().unwrap().insert(peer, conn.clone());
        Ok(conn)
    }

    async fn handle_pair_incoming(&self, conn: Connection) {
        let remote = conn.remote_id();
        let peer_str = remote.to_string();
        loop {
            let (mut send, mut recv) = match conn.accept_bi().await {
                Ok(s) => s,
                Err(_) => break,
            };
            let frame = match read_json_frame(&mut recv).await {
                Ok(f) => f,
                Err(e) => {
                    debug!("Pair read failed from {}: {}", remote.fmt_short(), e);
                    break;
                }
            };
            let Ok(protocol_msg) = ProtocolMessage::from_bytes(&frame) else {
                warn!("Invalid pairing frame from {}", remote.fmt_short());
                continue;
            };
            match protocol_msg {
                ProtocolMessage::Pairing(PairingMessage::Request(req)) => {
                    let (reply_tx, reply_rx) = oneshot::channel::<ProtocolMessage>();
                    let session_id = req.session_id.clone();
                    self.pending_pair_replies
                        .lock()
                        .unwrap()
                        .insert(session_id.clone(), (remote, reply_tx));
                    let _ = self
                        .event_tx
                        .send(NetworkEvent::PairingRequestReceived {
                            session_id: session_id.clone(),
                            peer_id: peer_str.clone(),
                            request: req,
                        })
                        .await;
                    let inner = self.clone();
                    tokio::spawn(async move {
                        match tokio::time::timeout(PAIR_REPLY_TIMEOUT, reply_rx).await {
                            Ok(Ok(reply_msg)) => {
                                let is_challenge = matches!(
                                    reply_msg,
                                    ProtocolMessage::Pairing(PairingMessage::Challenge(_))
                                );
                                if let Ok(bytes) = reply_msg.to_bytes() {
                                    if let Err(e) = write_json_frame(&mut send, &bytes).await {
                                        warn!(
                                            "Failed to write pairing reply to {}: {}",
                                            remote.fmt_short(),
                                            e
                                        );
                                        if is_challenge {
                                            let _ = inner
                                                .event_tx
                                                .send(NetworkEvent::PairingFailed {
                                                    session_id: session_id.clone(),
                                                    error: "PAIR_CONNECTION_LOST".to_string(),
                                                })
                                                .await;
                                        }
                                    }
                                }
                            }
                            Ok(Err(_)) => {
                                inner.pending_pair_replies.lock().unwrap().remove(&session_id);
                            }
                            Err(_) => {
                                inner.pending_pair_replies.lock().unwrap().remove(&session_id);
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::PairingFailed {
                                        session_id,
                                        error: "PAIR_TIMEOUT".to_string(),
                                    })
                                    .await;
                            }
                        }
                        let _ = send.finish();
                    });
                }
                ProtocolMessage::Pairing(PairingMessage::Confirm(confirm)) => {
                    let initiator_device_name = confirm
                        .device_name
                        .clone()
                        .unwrap_or_else(|| "Unknown Device".to_string());
                    let ack = PairingConfirm {
                        session_id: confirm.session_id.clone(),
                        success: confirm.success,
                        error: confirm.error.clone(),
                        device_name: None,
                    };
                    let ack_msg = ProtocolMessage::Pairing(PairingMessage::Confirm(ack));
                    if let Ok(bytes) = ack_msg.to_bytes() {
                        let _ = write_json_frame(&mut send, &bytes).await;
                    }
                    let _ = send.finish();

                    if confirm.success {
                        let _ = self
                            .event_tx
                            .send(NetworkEvent::PairingComplete {
                                session_id: confirm.session_id,
                                peer_id: peer_str.clone(),
                                device_name: initiator_device_name,
                            })
                            .await;
                    } else {
                        let _ = self
                            .event_tx
                            .send(NetworkEvent::PairingFailed {
                                session_id: confirm.session_id,
                                error: confirm
                                    .error
                                    .unwrap_or_else(|| "PAIR_CANCELLED".to_string()),
                            })
                            .await;
                    }
                }
                _ => {
                    debug!("Unexpected message on pair stream from {}", remote.fmt_short());
                }
            }
        }
    }

    // ------------------------------------------------------------------ INVITE_ALPN

    fn create_invite_code(&self) -> String {
        let mut token = [0u8; 16];
        rand::rng().fill_bytes(&mut token);
        let mut invites = self.invites.lock().unwrap();
        invites.retain(|_, t| t.elapsed() < INVITE_TTL);
        invites.insert(token, Instant::now());
        encode_invite_code(self.endpoint.id(), token)
    }

    fn take_invite(&self, token: &[u8]) -> bool {
        let Ok(token): Result<[u8; 16], _> = token.try_into() else {
            return false;
        };
        let mut invites = self.invites.lock().unwrap();
        match invites.remove(&token) {
            Some(created) => created.elapsed() < INVITE_TTL,
            None => false,
        }
    }

    async fn handle_invite_incoming(&self, conn: Connection) {
        let remote = conn.remote_id();
        let peer_str = remote.to_string();
        let (mut send, mut recv) = match conn.accept_bi().await {
            Ok(s) => s,
            Err(e) => {
                debug!("Invite accept_bi failed for {}: {}", remote.fmt_short(), e);
                return;
            }
        };
        let frame = match tokio::time::timeout(INVITE_TIMEOUT, read_json_frame(&mut recv)).await {
            Ok(Ok(f)) => f,
            Ok(Err(e)) => {
                debug!("Invite read failed from {}: {}", remote.fmt_short(), e);
                return;
            }
            Err(_) => {
                debug!("Invite read timed out from {}", remote.fmt_short());
                return;
            }
        };
        let req: InviteJoinRequest = match serde_json::from_slice(&frame) {
            Ok(r) => r,
            Err(e) => {
                warn!("Invalid invite request from {}: {}", remote.fmt_short(), e);
                return;
            }
        };

        let resp = self.process_invite_join(remote, peer_str, req).await;
        if let Ok(bytes) = serde_json::to_vec(&resp) {
            let _ = write_json_frame(&mut send, &bytes).await;
        }
        let _ = send.finish();
        let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
    }

    async fn process_invite_join(
        &self,
        remote: EndpointId,
        peer_str: String,
        req: InviteJoinRequest,
    ) -> InviteJoinResponse {
        let error_resp = |msg: &str| InviteJoinResponse {
            ok: false,
            device_name: String::new(),
            public_key: Vec::new(),
            error: Some(msg.to_string()),
        };

        if !self.take_invite(&req.token) {
            warn!("Rejected invite pairing with invalid/expired token from {}", remote.fmt_short());
            return error_resp("INVITE_EXPIRED");
        }
        if req.public_key.len() != 32 {
            return error_resp("Invalid public key length");
        }

        let state = crate::sync_core::state();
        let (our_name, our_pubkey, our_privkey) = {
            let id = state.device_identity.read().await;
            let Some(ref identity) = *id else {
                return error_resp("Host device identity not initialized");
            };
            let Some(ref privkey) = identity.private_key else {
                return error_resp("Host private key unavailable");
            };
            (
                identity.device_name.clone(),
                identity.public_key.clone(),
                privkey.clone(),
            )
        };

        let shared_secret = match crate::security::derive_shared_secret(&our_privkey, &req.public_key)
        {
            Ok(s) => s,
            Err(e) => {
                error!("Invite ECDH failed for {}: {}", remote.fmt_short(), e);
                return error_resp("Failed to derive shared secret");
            }
        };

        let peer_name = if req.device_name.trim().is_empty() {
            "Unknown Device".to_string()
        } else {
            req.device_name.trim().to_string()
        };

        let paired_peer = crate::storage::PairedPeer {
            peer_id: peer_str.clone(),
            device_name: peer_name.clone(),
            shared_secret,
            paired_at: Utc::now(),
            last_seen: Some(Utc::now()),
            last_known_addresses: Vec::new(),
        };

        {
            let mut peers = state.paired_peers.write().await;
            if let Some(existing) = peers.iter_mut().find(|p| p.peer_id == peer_str) {
                *existing = paired_peer;
            } else {
                peers.push(paired_peer);
            }
        }
        if let Err(e) = state.flush_paired_peers().await {
            warn!("Failed to flush paired peers after invite join: {}", e);
        }

        self.trusted_peers.write().await.insert(remote);
        {
            let mut discovered = state.discovered_peers.write().await;
            discovered.retain(|p| p.peer_id != peer_str);
        }

        let session_id = format!("invite-{}", hex::encode(&req.token[..4.min(req.token.len())]));
        crate::sync_core::emit(
            "pairing-complete",
            serde_json::json!({
                "sessionId": session_id,
                "peerId": peer_str,
                "deviceName": peer_name,
            }),
        );
        crate::tray::refresh_tray_global();
        crate::notify_online_peers_changed(state).await;
        info!("Paired new device {} via invite code", remote.fmt_short());

        InviteJoinResponse {
            ok: true,
            device_name: our_name,
            public_key: our_pubkey,
            error: None,
        }
    }

    async fn join_invite(
        &self,
        host_id: EndpointId,
        token: [u8; 16],
        device_name: String,
        public_key: Vec<u8>,
    ) -> Result<InviteJoinResponse, String> {
        let conn = tokio::time::timeout(INVITE_TIMEOUT, self.endpoint.connect(host_id, INVITE_ALPN))
            .await
            .map_err(|_| {
                warn!("Invite connect to {} timed out", host_id.fmt_short());
                "INVITE_TIMEOUT".to_string()
            })?
            .map_err(|e| {
                warn!("Invite connect to {} failed: {}", host_id.fmt_short(), e);
                "INVITE_UNREACHABLE".to_string()
            })?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| {
            warn!("Invite open_bi to {} failed: {}", host_id.fmt_short(), e);
            "PAIR_CONNECTION_LOST".to_string()
        })?;
        let req = InviteJoinRequest {
            token: token.to_vec(),
            device_name,
            public_key,
        };
        let bytes = serde_json::to_vec(&req).map_err(|e| {
            warn!("Invite request serialize failed: {}", e);
            "PAIR_CONNECTION_LOST".to_string()
        })?;
        write_json_frame(&mut send, &bytes).await.map_err(|e| {
            warn!("Invite request write to {} failed: {}", host_id.fmt_short(), e);
            "PAIR_CONNECTION_LOST".to_string()
        })?;
        let _ = send.finish();

        let resp_bytes = tokio::time::timeout(INVITE_TIMEOUT, read_json_frame(&mut recv))
            .await
            .map_err(|_| {
                warn!("Invite response from {} timed out", host_id.fmt_short());
                "INVITE_TIMEOUT".to_string()
            })?
            .map_err(|e| {
                warn!("Invite response read from {} failed: {}", host_id.fmt_short(), e);
                "PAIR_CONNECTION_LOST".to_string()
            })?;
        conn.close(0u32.into(), b"paired");

        let resp: InviteJoinResponse = serde_json::from_slice(&resp_bytes).map_err(|e| {
            warn!("Invite response parse from {} failed: {}", host_id.fmt_short(), e);
            "PAIR_CONNECTION_LOST".to_string()
        })?;
        if !resp.ok {
            warn!(
                "Invite rejected by {}: {:?}",
                host_id.fmt_short(),
                resp.error
            );
            return Err("INVITE_EXPIRED".to_string());
        }
        Ok(resp)
    }

    // ------------------------------------------------------------------ FILE_ALPN

    async fn get_or_dial_file_conn(&self, peer: EndpointId) -> Result<Connection, String> {
        let existing = self
            .file_conns
            .lock()
            .unwrap()
            .get(&peer)
            .filter(|c| c.close_reason().is_none())
            .cloned();
        if let Some(conn) = existing {
            return Ok(conn);
        }
        let conn = tokio::time::timeout(DIAL_TIMEOUT, self.endpoint.connect(peer, FILE_ALPN))
            .await
            .map_err(|_| "timeout".to_string())?
            .map_err(|e| e.to_string())?;
        self.file_conns.lock().unwrap().insert(peer, conn.clone());
        Ok(conn)
    }

    async fn send_file_request(
        &self,
        peer: EndpointId,
        request: FileRequest,
    ) -> Result<FileResponse, String> {
        if !self.is_trusted(&peer).await {
            return Err("Peer is not paired".into());
        }
        let mut last_err = String::new();
        for attempt in 0..2 {
            if attempt == 1 {
                self.file_conns.lock().unwrap().remove(&peer);
            }
            let conn = self.get_or_dial_file_conn(peer).await?;
            match conn.open_bi().await {
                Ok((mut send, mut recv)) => {
                    write_file_request(&mut send, &request)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = send.finish();
                    return read_file_response(&mut recv)
                        .await
                        .map_err(|e| e.to_string());
                }
                Err(e) => {
                    last_err = e.to_string();
                }
            }
        }
        Err(last_err)
    }

    async fn handle_file_incoming(&self, conn: Connection) {
        let remote = conn.remote_id();
        if !self.is_trusted(&remote).await {
            warn!("Rejected unpaired file connection from {}", remote.fmt_short());
            conn.close(1u32.into(), b"not paired");
            return;
        }
        let peer_str = remote.to_string();
        loop {
            let (mut send, mut recv) = match conn.accept_bi().await {
                Ok(s) => s,
                Err(_) => break,
            };
            let peer_id = peer_str.clone();
            tokio::spawn(async move {
                let req = match read_file_request(&mut recv).await {
                    Ok(r) => r,
                    Err(e) => {
                        debug!("Failed to read file request from {}: {}", peer_id, e);
                        return;
                    }
                };
                let res = crate::transfer::handle_inbound(peer_id.clone(), req).await;
                if let Err(e) = write_file_response(&mut send, &res).await {
                    debug!("Failed to write file response to {}: {}", peer_id, e);
                }
                let _ = send.finish();
            });
        }
    }
}

pub struct NetworkManager {
    inner: Inner,
    router: Router,
    command_rx: mpsc::Receiver<NetworkCommand>,
    mdns_task: tokio::task::JoinHandle<()>,
    consecutive_empty_reconnects: u32,
}

impl NetworkManager {
    pub async fn new(
        command_rx: mpsc::Receiver<NetworkCommand>,
        event_tx: mpsc::Sender<NetworkEvent>,
        secret_key_bytes: [u8; 32],
        device_name: String,
        lan_only: bool,
        initial_trusted_peers: HashSet<EndpointId>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let secret_key = SecretKey::from_bytes(&secret_key_bytes);
        let memory = MemoryLookup::new();
        let builder = if lan_only {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
        } else {
            Endpoint::builder(presets::N0)
        };
        let mut builder = builder
            .dns_resolver(dns_resolver())
            .secret_key(secret_key)
            .address_lookup(memory.clone());
        if let Some(ud) = truncate_user_data(&device_name) {
            builder = builder.user_data_for_address_lookup(ud);
        }
        let endpoint = builder.bind().await?;
        let local_id = endpoint.id();
        info!("Local endpoint ID: {} (lan_only={})", local_id, lan_only);

        let mdns = MdnsAddressLookup::builder()
            .service_name("clipper")
            .build(local_id)?;
        match endpoint.address_lookup() {
            Ok(services) => {
                services.add(mdns.clone());
                info!("mDNS local discovery enabled (service=clipper)");
            }
            Err(e) => warn!("Failed to register mDNS address lookup: {}", e),
        }

        let inner = Inner {
            endpoint: endpoint.clone(),
            memory,
            event_tx: event_tx.clone(),
            trusted_peers: Arc::new(RwLock::new(initial_trusted_peers)),
            active_peers: Arc::new(Mutex::new(HashMap::new())),
            file_conns: Arc::new(Mutex::new(HashMap::new())),
            pair_conns: Arc::new(Mutex::new(HashMap::new())),
            pending_pair_replies: Arc::new(Mutex::new(HashMap::new())),
            discovered_peers: Arc::new(RwLock::new(HashMap::new())),
            invites: Arc::new(Mutex::new(HashMap::new())),
            dialing: Arc::new(Mutex::new(HashSet::new())),
            device_name: Arc::new(RwLock::new(device_name)),
            next_conn: Arc::new(AtomicU64::new(1)),
        };

        let router = Router::builder(endpoint)
            .accept(SYNC_ALPN, SyncProto(inner.clone()))
            .accept(PAIR_ALPN, PairProto(inner.clone()))
            .accept(INVITE_ALPN, InviteProto(inner.clone()))
            .accept(FILE_ALPN, FileProto(inner.clone()))
            .spawn();

        // Spawn passive mDNS discovery task
        let mdns_inner = inner.clone();
        let mdns_task = tokio::spawn(async move {
            let mut stream = mdns.subscribe().await;
            while let Some(event) = stream.next().await {
                match event {
                    DiscoveryEvent::Discovered { endpoint_info, .. } => {
                        let peer_id = endpoint_info.endpoint_id;
                        if peer_id == local_id {
                            continue;
                        }
                        mdns_inner.memory.add_endpoint_info(endpoint_info.clone());
                        let device_name = endpoint_info
                            .data
                            .user_data()
                            .map(|u| u.to_string())
                            .filter(|s| !s.is_empty());
                        let addresses: Vec<String> = endpoint_info
                            .data
                            .addrs()
                            .map(|a| a.to_string())
                            .collect();
                        let discovered = DiscoveredPeer {
                            peer_id: peer_id.to_string(),
                            device_name,
                            addresses,
                            discovered_at: Utc::now(),
                            is_paired: mdns_inner.is_trusted(&peer_id).await,
                        };
                        mdns_inner
                            .discovered_peers
                            .write()
                            .await
                            .insert(peer_id, discovered.clone());
                        let _ = mdns_inner
                            .event_tx
                            .send(NetworkEvent::PeerDiscovered(discovered))
                            .await;
                        if mdns_inner.is_trusted(&peer_id).await {
                            mdns_inner.spawn_dial_sync(peer_id);
                        }
                    }
                    DiscoveryEvent::Expired { endpoint_id } => {
                        if endpoint_id == local_id {
                            continue;
                        }
                        mdns_inner.discovered_peers.write().await.remove(&endpoint_id);
                        let _ = mdns_inner
                            .event_tx
                            .send(NetworkEvent::PeerLost(endpoint_id.to_string()))
                            .await;
                    }
                    _ => {}
                }
            }
        });

        Ok(Self {
            inner,
            router,
            command_rx,
            mdns_task,
            consecutive_empty_reconnects: 0,
        })
    }

    pub fn local_peer_id(&self) -> String {
        self.inner.endpoint.id().to_string()
    }

    pub async fn run(&mut self) {
        let _ = self
            .inner
            .event_tx
            .send(NetworkEvent::StatusChanged(NetworkStatus::Connected))
            .await;

        // Kick off initial dials to all already-paired peers
        let trusted: Vec<EndpointId> = self
            .inner
            .trusted_peers
            .read()
            .await
            .iter()
            .copied()
            .collect();
        for peer in trusted {
            self.inner.spawn_dial_sync(peer);
        }

        while let Some(command) = self.command_rx.recv().await {
            if matches!(command, NetworkCommand::Shutdown) {
                info!("Network manager shutting down");
                self.mdns_task.abort();
                if let Err(e) = self.router.shutdown().await {
                    warn!("Error shutting down iroh router: {}", e);
                }
                return;
            }
            self.handle_command(command).await;
        }

        self.mdns_task.abort();
        let _ = self.router.shutdown().await;
    }

    async fn handle_command(&mut self, command: NetworkCommand) {
        match command {
            NetworkCommand::StartListening | NetworkCommand::StopListening => {
                debug!("Ignoring StartListening/StopListening on iroh endpoint");
            }
            NetworkCommand::Shutdown => {}

            NetworkCommand::SendClipboard { peer_id, message } => {
                let sent = match EndpointId::from_str(&peer_id) {
                    Ok(peer) => {
                        let sent = self
                            .inner
                            .send_to_peer(&peer, ProtocolMessage::Clipboard(message.clone()));
                        if !sent && self.inner.is_trusted(&peer).await {
                            self.inner.spawn_dial_sync(peer);
                        }
                        sent
                    }
                    Err(_) => {
                        warn!("SendClipboard called with invalid peer_id: {}", peer_id);
                        false
                    }
                };
                let _ = self
                    .inner
                    .event_tx
                    .send(NetworkEvent::ClipboardSent {
                        id: message.id,
                        peer_count: usize::from(sent),
                    })
                    .await;
            }

            NetworkCommand::SendPairingRequest { peer_id, message } => {
                let Ok(peer) = EndpointId::from_str(&peer_id) else {
                    let _ = self
                        .inner
                        .event_tx
                        .send(NetworkEvent::OutboundPairingFailed {
                            peer_id,
                            error: "PAIR_UNREACHABLE".to_string(),
                        })
                        .await;
                    return;
                };
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let mut streams = None;
                    for attempt in 0..2 {
                        if attempt == 1 {
                            inner.pair_conns.lock().unwrap().remove(&peer);
                        }
                        let conn = match inner.get_or_dial_pair_conn(peer).await {
                            Ok(c) => c,
                            Err(code) => {
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::OutboundPairingFailed {
                                        peer_id,
                                        error: code,
                                    })
                                    .await;
                                return;
                            }
                        };
                        match conn.open_bi().await {
                            Ok(s) => {
                                streams = Some(s);
                                break;
                            }
                            Err(e) => {
                                warn!(
                                    "Pair open_bi to {} failed (attempt {}): {}",
                                    peer.fmt_short(),
                                    attempt + 1,
                                    e
                                );
                            }
                        }
                    }
                    let Some((mut send, mut recv)) = streams else {
                        inner.pair_conns.lock().unwrap().remove(&peer);
                        let _ = inner
                            .event_tx
                            .send(NetworkEvent::OutboundPairingFailed {
                                peer_id,
                                error: "PAIR_CONNECTION_LOST".to_string(),
                            })
                            .await;
                        return;
                    };
                    if let Err(e) = write_json_frame(&mut send, &message).await {
                        warn!(
                            "Pair request write to {} failed: {}",
                            peer.fmt_short(),
                            e
                        );
                        let _ = inner
                            .event_tx
                            .send(NetworkEvent::OutboundPairingFailed {
                                peer_id,
                                error: "PAIR_CONNECTION_LOST".to_string(),
                            })
                            .await;
                        return;
                    }
                    let _ = send.finish();

                    let resp_bytes =
                        match tokio::time::timeout(PAIR_REPLY_TIMEOUT, read_json_frame(&mut recv))
                            .await
                        {
                            Ok(Ok(b)) => b,
                            Ok(Err(e)) => {
                                warn!(
                                    "Pair response read from {} failed: {}",
                                    peer.fmt_short(),
                                    e
                                );
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::OutboundPairingFailed {
                                        peer_id,
                                        error: "PAIR_CONNECTION_LOST".to_string(),
                                    })
                                    .await;
                                return;
                            }
                            Err(_) => {
                                warn!("Pair response from {} timed out", peer.fmt_short());
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::OutboundPairingFailed {
                                        peer_id,
                                        error: "PAIR_TIMEOUT".to_string(),
                                    })
                                    .await;
                                return;
                            }
                        };

                    if let Ok(ProtocolMessage::Pairing(pairing_msg)) =
                        ProtocolMessage::from_bytes(&resp_bytes)
                    {
                        match pairing_msg {
                            PairingMessage::Challenge(challenge) => {
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::PairingPinReady {
                                        session_id: challenge.session_id,
                                        pin: challenge.pin,
                                        peer_device_name: challenge.device_name,
                                        peer_public_key: challenge.public_key,
                                    })
                                    .await;
                            }
                            PairingMessage::Confirm(confirm) if !confirm.success => {
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::PairingFailed {
                                        session_id: confirm.session_id,
                                        error: confirm
                                            .error
                                            .unwrap_or_else(|| "PAIR_REJECTED".to_string()),
                                    })
                                    .await;
                            }
                            _ => {}
                        }
                    }
                });
            }

            NetworkCommand::SendPairingChallenge {
                peer_id,
                session_id,
                pin,
                device_name,
                public_key,
            } => {
                if let Some((_, tx)) = self.inner.pending_pair_replies.lock().unwrap().remove(&session_id)
                {
                    let challenge = super::protocol::PairingChallenge {
                        session_id,
                        pin,
                        device_name,
                        public_key,
                    };
                    let _ = tx.send(ProtocolMessage::Pairing(PairingMessage::Challenge(
                        challenge,
                    )));
                } else {
                    warn!("No pending pairing stream for session {} (peer {})", session_id, peer_id);
                }
            }

            NetworkCommand::RejectPairing {
                peer_id,
                session_id,
            } => {
                if let Some((_, tx)) = self.inner.pending_pair_replies.lock().unwrap().remove(&session_id)
                {
                    let confirm = PairingConfirm {
                        session_id,
                        success: false,
                        error: Some("PAIR_REJECTED".to_string()),
                        device_name: None,
                    };
                    let _ = tx.send(ProtocolMessage::Pairing(PairingMessage::Confirm(confirm)));
                } else {
                    warn!(
                        "No pending pairing stream to reject for session {} (peer {})",
                        session_id, peer_id
                    );
                }
            }

            NetworkCommand::CancelPairing {
                peer_id,
                session_id,
            } => {
                if let Some((_, tx)) = self.inner.pending_pair_replies.lock().unwrap().remove(&session_id)
                {
                    let confirm = PairingConfirm {
                        session_id,
                        success: false,
                        error: Some("PAIR_CANCELLED".to_string()),
                        device_name: None,
                    };
                    let _ = tx.send(ProtocolMessage::Pairing(PairingMessage::Confirm(confirm)));
                }
                if let Ok(peer) = EndpointId::from_str(&peer_id) {
                    if let Some(conn) = self.inner.pair_conns.lock().unwrap().remove(&peer) {
                        conn.close(0u32.into(), b"cancelled");
                    }
                }
            }

            NetworkCommand::SendPairingConfirm {
                peer_id,
                session_id,
                success,
                device_name,
            } => {
                let Ok(peer) = EndpointId::from_str(&peer_id) else {
                    let _ = self
                        .inner
                        .event_tx
                        .send(NetworkEvent::PairingFailed {
                            session_id,
                            error: "PAIR_UNREACHABLE".to_string(),
                        })
                        .await;
                    return;
                };
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let confirm = PairingConfirm {
                        session_id: session_id.clone(),
                        success,
                        error: None,
                        device_name: Some(device_name),
                    };
                    let Ok(bytes) =
                        ProtocolMessage::Pairing(PairingMessage::Confirm(confirm)).to_bytes()
                    else {
                        return;
                    };
                    let mut streams = None;
                    for attempt in 0..2 {
                        if attempt == 1 {
                            inner.pair_conns.lock().unwrap().remove(&peer);
                        }
                        let conn = match inner.get_or_dial_pair_conn(peer).await {
                            Ok(c) => c,
                            Err(code) => {
                                let _ = inner
                                    .event_tx
                                    .send(NetworkEvent::PairingFailed {
                                        session_id,
                                        error: code,
                                    })
                                    .await;
                                return;
                            }
                        };
                        match conn.open_bi().await {
                            Ok(s) => {
                                streams = Some(s);
                                break;
                            }
                            Err(e) => {
                                warn!(
                                    "Pair confirm open_bi to {} failed (attempt {}): {}",
                                    peer.fmt_short(),
                                    attempt + 1,
                                    e
                                );
                            }
                        }
                    }
                    let Some((mut send, mut recv)) = streams else {
                        inner.pair_conns.lock().unwrap().remove(&peer);
                        let _ = inner
                            .event_tx
                            .send(NetworkEvent::PairingFailed {
                                session_id,
                                error: "PAIR_CONNECTION_LOST".to_string(),
                            })
                            .await;
                        return;
                    };
                    if let Err(e) = write_json_frame(&mut send, &bytes).await {
                        warn!(
                            "Pair confirm write to {} failed: {}",
                            peer.fmt_short(),
                            e
                        );
                        let _ = inner
                            .event_tx
                            .send(NetworkEvent::PairingFailed {
                                session_id,
                                error: "PAIR_CONNECTION_LOST".to_string(),
                            })
                            .await;
                        return;
                    }
                    let _ = send.finish();

                    match tokio::time::timeout(DIAL_TIMEOUT, read_json_frame(&mut recv)).await {
                        Ok(Ok(resp_bytes)) => {
                            if let Ok(ProtocolMessage::Pairing(PairingMessage::Confirm(ack))) =
                                ProtocolMessage::from_bytes(&resp_bytes)
                            {
                                if ack.success {
                                    let _ = inner
                                        .event_tx
                                        .send(NetworkEvent::PairingComplete {
                                            session_id: ack.session_id,
                                            peer_id,
                                            device_name: "Unknown".to_string(),
                                        })
                                        .await;
                                } else {
                                    let _ = inner
                                        .event_tx
                                        .send(NetworkEvent::PairingFailed {
                                            session_id: ack.session_id,
                                            error: ack
                                                .error
                                                .unwrap_or_else(|| "PAIR_REJECTED".to_string()),
                                        })
                                        .await;
                                }
                            }
                        }
                        Ok(Err(e)) => {
                            warn!(
                                "Pair confirm ack read from {} failed: {}",
                                peer.fmt_short(),
                                e
                            );
                            let _ = inner
                                .event_tx
                                .send(NetworkEvent::PairingFailed {
                                    session_id,
                                    error: "PAIR_CONNECTION_LOST".to_string(),
                                })
                                .await;
                        }
                        Err(_) => {
                            warn!("Pair confirm ack from {} timed out", peer.fmt_short());
                            let _ = inner
                                .event_tx
                                .send(NetworkEvent::PairingFailed {
                                    session_id,
                                    error: "PAIR_TIMEOUT".to_string(),
                                })
                                .await;
                        }
                    }
                    if let Some(conn) = inner.pair_conns.lock().unwrap().remove(&peer) {
                        conn.close(0u32.into(), b"paired");
                    }
                });
            }

            NetworkCommand::GetPeers => {
                let peers: Vec<DiscoveredPeer> = self
                    .inner
                    .discovered_peers
                    .read()
                    .await
                    .values()
                    .cloned()
                    .collect();
                for peer in peers {
                    let _ = self
                        .inner
                        .event_tx
                        .send(NetworkEvent::PeerDiscovered(peer))
                        .await;
                }
            }

            NetworkCommand::SendFileRequest {
                peer_id,
                request,
                reply,
            } => {
                let Ok(peer) = EndpointId::from_str(&peer_id) else {
                    let _ = reply.send(Err("Bad peer id".to_string()));
                    return;
                };
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let res = inner.send_file_request(peer, request).await;
                    let _ = reply.send(res);
                });
            }

            NetworkCommand::RefreshNetwork => {
                info!("Network changed: notifying iroh endpoint");
                self.inner.endpoint.network_change().await;
                let stale_file: Vec<Connection> = self
                    .inner
                    .file_conns
                    .lock()
                    .unwrap()
                    .drain()
                    .map(|(_, c)| c)
                    .collect();
                for conn in stale_file {
                    conn.close(0u32.into(), b"network_change");
                }
                let stale_pair: Vec<Connection> = self
                    .inner
                    .pair_conns
                    .lock()
                    .unwrap()
                    .drain()
                    .map(|(_, c)| c)
                    .collect();
                for conn in stale_pair {
                    conn.close(0u32.into(), b"network_change");
                }
                let trusted: Vec<EndpointId> = self
                    .inner
                    .trusted_peers
                    .read()
                    .await
                    .iter()
                    .copied()
                    .collect();
                for peer in trusted {
                    self.inner.spawn_dial_sync_force(peer);
                }
            }

            NetworkCommand::ReconnectPeers {
                paired_peer_addresses,
            } => {
                let mut targets: HashSet<EndpointId> =
                    self.inner.trusted_peers.read().await.clone();
                for (peer_id_str, _) in paired_peer_addresses {
                    if let Ok(pid) = EndpointId::from_str(&peer_id_str) {
                        if self.inner.is_trusted(&pid).await {
                            targets.insert(pid);
                        }
                    }
                }
                let any_open = targets.iter().any(|p| self.inner.has_open_peer(p));
                if targets.is_empty() || any_open {
                    self.consecutive_empty_reconnects = 0;
                } else {
                    if self.consecutive_empty_reconnects > 0 {
                        info!(
                            "Consecutive empty reconnects ({}): notifying iroh endpoint of network change",
                            self.consecutive_empty_reconnects
                        );
                        self.inner.endpoint.network_change().await;
                    }
                    self.consecutive_empty_reconnects =
                        self.consecutive_empty_reconnects.saturating_add(1);
                }
                let mut dialed = 0usize;
                for peer in targets {
                    if !self.inner.has_open_peer(&peer) {
                        self.inner.spawn_dial_sync(peer);
                        dialed += 1;
                    }
                }
                debug!("ReconnectPeers initiated {} sync dial(s)", dialed);
                if dialed == 0 {
                    crate::sync_core::state()
                        .dials_complete_notify
                        .notify_waiters();
                }
            }

            NetworkCommand::RefreshPeer { peer_id } => {
                if let Ok(pid) = EndpointId::from_str(&peer_id) {
                    if let Some(peer) = self.inner.discovered_peers.read().await.get(&pid).cloned()
                    {
                        let _ = self
                            .inner
                            .event_tx
                            .send(NetworkEvent::PeerDiscovered(peer))
                            .await;
                    }
                }
            }

            NetworkCommand::AnnounceDeviceName { device_name } => {
                *self.inner.device_name.write().await = device_name.clone();
                self.inner
                    .endpoint
                    .set_user_data_for_address_lookup(truncate_user_data(&device_name));
                let msg = ProtocolMessage::DeviceAnnounce(DeviceAnnounceMessage {
                    peer_id: self.inner.endpoint.id().to_string(),
                    device_name,
                    timestamp: Utc::now(),
                });
                let _ = self.inner.broadcast_msg(&msg);
            }

            NetworkCommand::RequestSync { peer_id } => {
                if let Ok(peer) = EndpointId::from_str(&peer_id) {
                    let msg = ProtocolMessage::Sync(SyncMessage::Request {
                        peer_id: self.inner.endpoint.id().to_string(),
                    });
                    if !self.inner.send_to_peer(&peer, msg) {
                        debug!("Cannot send SyncRequest to {}: not connected", peer_id);
                    }
                }
            }

            NetworkCommand::RequestContent { peer_id, hash } => {
                if let Ok(peer) = EndpointId::from_str(&peer_id) {
                    let msg = ProtocolMessage::Sync(SyncMessage::ContentRequest { hash });
                    if !self.inner.send_to_peer(&peer, msg) {
                        debug!("Cannot send ContentRequest to {}: not connected", peer_id);
                    }
                }
            }

            NetworkCommand::SendHashListResponse { peer_id, hashes } => {
                if let Ok(peer) = EndpointId::from_str(&peer_id) {
                    let msg = ProtocolMessage::Sync(SyncMessage::HashListResponse { hashes });
                    if !self.inner.send_to_peer(&peer, msg) {
                        debug!(
                            "Cannot send HashListResponse to {}: not connected",
                            peer_id
                        );
                    }
                }
            }

            NetworkCommand::SendContentResponse { peer_id, message } => {
                if let Ok(peer) = EndpointId::from_str(&peer_id) {
                    let msg = ProtocolMessage::Sync(SyncMessage::ContentResponse { message });
                    if !self.inner.send_to_peer(&peer, msg) {
                        debug!("Cannot send ContentResponse to {}: not connected", peer_id);
                    }
                }
            }

            NetworkCommand::AddTrustedPeer { peer_id } => {
                if let Ok(pid) = EndpointId::from_str(&peer_id) {
                    self.inner.trusted_peers.write().await.insert(pid);
                    self.inner.spawn_dial_sync(pid);
                }
            }

            NetworkCommand::RemoveTrustedPeer { peer_id } => {
                if let Ok(pid) = EndpointId::from_str(&peer_id) {
                    self.inner.trusted_peers.write().await.remove(&pid);
                    self.inner.drop_peer(pid).await;
                }
            }

            NetworkCommand::CreatePairingInvite { reply } => {
                let code = self.inner.create_invite_code();
                let _ = reply.send(Ok(code));
            }

            NetworkCommand::JoinPairingInvite {
                host_id,
                token,
                device_name,
                public_key,
                reply,
            } => {
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let res = inner
                        .join_invite(host_id, token, device_name, public_key)
                        .await;
                    let _ = reply.send(res);
                });
            }
        }
    }
}

async fn write_json_frame(send: &mut SendStream, bytes: &[u8]) -> std::io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large")
    })?;
    if len as usize > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    send.write_all(&len.to_be_bytes())
        .await
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e))?;
    send.write_all(bytes)
        .await
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e))?;
    Ok(())
}

async fn read_json_frame(recv: &mut RecvStream) -> std::io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e))?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("frame too large: {len}"),
        ));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e))?;
    Ok(buf)
}

#[derive(Clone)]
struct SyncProto(Inner);

impl std::fmt::Debug for SyncProto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncProto")
    }
}

impl ProtocolHandler for SyncProto {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        self.0.handle_sync_incoming(connection).await;
        Ok(())
    }
}

#[derive(Clone)]
struct PairProto(Inner);

impl std::fmt::Debug for PairProto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairProto")
    }
}

impl ProtocolHandler for PairProto {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        self.0.handle_pair_incoming(connection).await;
        Ok(())
    }
}

#[derive(Clone)]
struct InviteProto(Inner);

impl std::fmt::Debug for InviteProto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InviteProto")
    }
}

impl ProtocolHandler for InviteProto {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        self.0.handle_invite_incoming(connection).await;
        Ok(())
    }
}

#[derive(Clone)]
struct FileProto(Inner);

impl std::fmt::Debug for FileProto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileProto")
    }
}

impl ProtocolHandler for FileProto {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        self.0.handle_file_incoming(connection).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    #[test]
    fn is_valid_endpoint_id_accepts_iroh_hex_and_rejects_legacy() {
        let key = SecretKey::generate();
        let valid_id = key.public().to_string();
        assert!(is_valid_endpoint_id(&valid_id));

        // Legacy libp2p base58 PeerId
        assert!(!is_valid_endpoint_id(
            "12D3KooWRjN2wVJqH3vF9xQ4kL8mN7pR2sT5uV6wX1yZ3aB4cD5e"
        ));
        assert!(!is_valid_endpoint_id(""));
        assert!(!is_valid_endpoint_id("not-an-id"));
    }

    #[test]
    fn invite_code_round_trip_and_normalization() {
        let host_id = SecretKey::generate().public();
        let token = [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let code = encode_invite_code(host_id, token);
        assert!(code.starts_with("CLP1-"));

        let (decoded_id, decoded_token) = decode_invite_code(&code).expect("decode round-trip");
        assert_eq!(decoded_id, host_id);
        assert_eq!(decoded_token, token);

        // Lowercase + whitespace
        let messy = format!("  {} \n ", code.to_lowercase());
        let (decoded_id2, decoded_token2) =
            decode_invite_code(&messy).expect("decode normalized");
        assert_eq!(decoded_id2, host_id);
        assert_eq!(decoded_token2, token);

        // Invalid prefix / length / garbage
        assert_eq!(
            decode_invite_code("NP1-AAAA"),
            Err("INVITE_INVALID_PREFIX".to_string())
        );
        assert_eq!(
            decode_invite_code("CLP1-AAAA"),
            Err("INVITE_CORRUPTED".to_string())
        );
        assert_eq!(
            decode_invite_code("CLP1-!!!"),
            Err("INVITE_CORRUPTED".to_string())
        );
    }

    #[test]
    fn classify_transport_addr_covers_lan_p2p_and_relay() {
        let ip_addr = |s: &str| TransportAddr::Ip(s.parse::<SocketAddr>().unwrap());

        assert_eq!(
            classify_transport_addr(&ip_addr("192.168.1.10:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("10.0.0.5:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("172.16.0.5:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("169.254.1.2:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("127.0.0.1:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("8.8.8.8:443")),
            PeerConnectionType::P2p
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("[fe80::1]:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("[fd12:3456:789a::1]:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("[::1]:1234")),
            PeerConnectionType::Lan
        );
        assert_eq!(
            classify_transport_addr(&ip_addr("[2001:4860:4860::8888]:443")),
            PeerConnectionType::P2p
        );
        assert_eq!(
            classify_transport_addr(&TransportAddr::Relay(
                "https://relay.example.com/".parse().unwrap()
            )),
            PeerConnectionType::Relay
        );
    }

    #[test]
    fn is_priority_msg_classifies_control_and_bulk_payloads() {
        let make_clip = |len: usize, content_type: Option<&str>, file_name: Option<&str>| {
            ClipboardMessage {
                id: "id".to_string(),
                content_hash: "hash".to_string(),
                encrypted_content: vec![0u8; len],
                timestamp: Utc::now(),
                origin_device_id: "dev".to_string(),
                origin_device_name: "Dev".to_string(),
                content_type: content_type.map(str::to_string),
                file_name: file_name.map(str::to_string),
            }
        };

        assert!(is_priority_msg(&ProtocolMessage::DeviceAnnounce(
            DeviceAnnounceMessage {
                peer_id: "p".to_string(),
                device_name: "d".to_string(),
                timestamp: Utc::now(),
            }
        )));
        assert!(is_priority_msg(&ProtocolMessage::Sync(
            SyncMessage::Request {
                peer_id: "p".to_string(),
            }
        )));
        assert!(is_priority_msg(&ProtocolMessage::Sync(
            SyncMessage::HashListResponse { hashes: vec![] }
        )));
        assert!(is_priority_msg(&ProtocolMessage::Sync(
            SyncMessage::ContentRequest {
                hash: "h".to_string(),
            }
        )));
        assert!(is_priority_msg(&ProtocolMessage::Clipboard(make_clip(
            16 * 1024,
            None,
            None
        ))));
        assert!(is_priority_msg(&ProtocolMessage::Sync(
            SyncMessage::ContentResponse {
                message: make_clip(1024, None, None),
            }
        )));

        assert!(!is_priority_msg(&ProtocolMessage::Clipboard(make_clip(
            100,
            Some("image/jpeg"),
            None
        ))));
        assert!(!is_priority_msg(&ProtocolMessage::Clipboard(make_clip(
            100,
            None,
            Some("shot.png")
        ))));
        assert!(!is_priority_msg(&ProtocolMessage::Clipboard(make_clip(
            16 * 1024 + 1,
            None,
            None
        ))));
        assert!(!is_priority_msg(&ProtocolMessage::Sync(
            SyncMessage::ContentResponse {
                message: make_clip(16 * 1024 + 1, None, None),
            }
        )));
        assert!(!is_priority_msg(&ProtocolMessage::Sync(
            SyncMessage::ContentResponse {
                message: make_clip(100, Some("image/jpeg"), None),
            }
        )));
    }
}
