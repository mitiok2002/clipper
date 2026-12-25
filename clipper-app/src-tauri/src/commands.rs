use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri::State;
use tracing::{debug, info, warn};

use crate::clipboard::ClipboardEntry;
use crate::error::{ClipperError, Result};
use crate::network::{DiscoveredPeer, NetworkCommand, NetworkStatus};
use crate::security::{generate_pin, PairingSession, PairingState};
use crate::state::AppState;
use crate::storage::{save_settings, AppSettings, PairedPeer, ScreenLockMode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub peer_id: Option<String>,
    #[serde(rename = "liveUpdatesSupported")]
    pub live_updates_supported: bool,
}

// Network commands
#[tauri::command]
pub async fn get_network_status(state: State<'_, AppState>) -> Result<NetworkStatus> {
    let status = state.network_status.read().await;
    Ok(status.clone())
}

#[tauri::command]
pub async fn start_network(state: State<'_, AppState>) -> Result<()> {
    let tx = state.network_command_tx.read().await;
    if let Some(tx) = tx.as_ref() {
        tx.send(NetworkCommand::StartListening)
            .await
            .map_err(|_| ClipperError::ChannelSend)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn stop_network(state: State<'_, AppState>) -> Result<()> {
    let tx = state.network_command_tx.read().await;
    if let Some(tx) = tx.as_ref() {
        tx.send(NetworkCommand::StopListening)
            .await
            .map_err(|_| ClipperError::ChannelSend)?;
    }
    Ok(())
}

/// Force reconnection to all discovered and paired peers.
/// Call this when the app resumes from background on mobile.
/// Uses paired peers' last-known addresses as fallback when mDNS hasn't rediscovered them.
#[tauri::command]
pub async fn reconnect_peers(state: State<'_, AppState>) -> Result<()> {
    // Get paired peers with their last-known addresses for reconnection fallback
    let paired_peer_addresses: Vec<(String, Vec<String>)> = {
        let peers = state.paired_peers.read().await;
        peers
            .iter()
            .filter(|p| !p.last_known_addresses.is_empty())
            .map(|p| (p.peer_id.clone(), p.last_known_addresses.clone()))
            .collect()
    };

    let tx = state.network_command_tx.read().await;
    if let Some(tx) = tx.as_ref() {
        tx.send(NetworkCommand::ReconnectPeers {
            paired_peer_addresses,
        })
        .await
        .map_err(|_| ClipperError::ChannelSend)?;
    }
    Ok(())
}

/// Update app visibility state (called from frontend on visibility change).
/// This ensures backend is the single source of truth for foreground state.
#[tauri::command]
pub async fn set_app_visibility(state: State<'_, AppState>, visible: bool) -> Result<()> {
    let mut fg = state.is_foreground.write().await;
    *fg = visible;
    debug!("App visibility set to: {}", visible);
    Ok(())
}

/// Response from process_pending_clipboard
#[derive(Debug, Clone, Serialize)]
pub struct PendingClipboardResponse {
    pub content: String,
    pub from_device: String,
}

/// Process any pending clipboard content that was received while app was in background.
/// Call this when the app becomes visible on mobile (from visibilitychange event).
/// Returns the pending clipboard content if any was waiting.
#[tauri::command]
pub async fn process_pending_clipboard(
    state: State<'_, AppState>,
) -> Result<Option<PendingClipboardResponse>> {
    use tracing::info;

    // Mark as foreground
    {
        let mut fg = state.is_foreground.write().await;
        *fg = true;
    }

    // Take pending clipboard if any
    let pending = {
        let mut p = state.pending_clipboard.write().await;
        p.take()
    };

    if let Some(pending) = pending {
        info!(
            "Processing pending clipboard from {} ({} chars)",
            pending.from_device,
            pending.content.len()
        );

        // Try to copy to clipboard
        if let Err(e) =
            crate::clipboard::monitor::set_clipboard_content(&pending.content)
        {
            tracing::error!("Failed to set pending clipboard: {}", e);
            return Err(ClipperError::Clipboard(e.to_string()));
        }

        info!("Pending clipboard copied successfully");
        Ok(Some(PendingClipboardResponse {
            content: pending.content,
            from_device: pending.from_device,
        }))
    } else {
        Ok(None)
    }
}

// Peer management
#[tauri::command]
pub async fn get_discovered_peers(state: State<'_, AppState>) -> Result<Vec<DiscoveredPeer>> {
    let discovered = state.discovered_peers.read().await;
    let paired = state.paired_peers.read().await;

    // Filter out peers that are already paired
    let filtered: Vec<DiscoveredPeer> = discovered
        .iter()
        .filter(|d| !paired.iter().any(|p| p.peer_id == d.peer_id))
        .cloned()
        .collect();

    Ok(filtered)
}

#[tauri::command]
pub async fn get_paired_peers(state: State<'_, AppState>) -> Result<Vec<PairedPeer>> {
    let peers = state.paired_peers.read().await;
    Ok(peers.clone())
}

#[tauri::command]
pub async fn remove_paired_peer(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
) -> Result<()> {
    use crate::network::DiscoveredPeer;
    use chrono::Utc;
    use tauri::Emitter;

    // Get the peer info before removing (we'll use it to re-emit as discovered)
    let peer_info = {
        let peers = state.paired_peers.read().await;
        peers
            .iter()
            .find(|p| p.peer_id == peer_id)
            .map(|p| (p.peer_id.clone(), p.device_name.clone()))
    };

    // Remove from paired list and flush to vault immediately
    {
        let mut peers = state.paired_peers.write().await;
        peers.retain(|p| p.peer_id != peer_id);
    }
    state.ready_peers.write().await.remove(&peer_id);
    state.peer_connection_types.write().await.remove(&peer_id);
    // Flush-on-write: persist immediately to prevent data loss
    state.flush_paired_peers().await?;

    // Revoke trust and drop active iroh connections immediately
    if let Some(tx) = state.network_command_tx.read().await.as_ref() {
        let _ = tx
            .send(NetworkCommand::RemoveTrustedPeer {
                peer_id: peer_id.clone(),
            })
            .await;
    }

    // Emit directly using the info we have from the paired peer
    // This ensures the peer appears in discovered list with correct device name
    if let Some((pid, device_name)) = peer_info {
        let discovered = DiscoveredPeer {
            peer_id: pid.clone(),
            device_name: Some(device_name),
            addresses: vec![], // We don't have addresses, but that's okay for display
            discovered_at: Utc::now(),
            is_paired: false,
        };

        // Add to discovered peers state
        {
            let mut peers = state.discovered_peers.write().await;
            if !peers.iter().any(|p| p.peer_id == pid) {
                peers.push(discovered.clone());
            }
        }

        // Emit to frontend
        let _ = app_handle.emit("peer-discovered", discovered);
    }

    crate::tray::refresh_tray_global();
    crate::notify_online_peers_changed(&state).await;

    Ok(())
}

// Pairing flow
#[tauri::command]
pub async fn initiate_pairing(state: State<'_, AppState>, peer_id: String) -> Result<String> {
    // Check if already paired
    if state.is_peer_paired(&peer_id).await {
        return Err(ClipperError::AlreadyPaired(peer_id));
    }

    // Ensure networking is up before registering a pairing session
    let tx = state
        .network_command_tx
        .read()
        .await
        .clone()
        .ok_or_else(|| ClipperError::Network("NETWORK_NOT_RUNNING".into()))?;

    // Send pairing request through network
    let device_identity = state.device_identity.read().await;
    let identity = device_identity
        .as_ref()
        .ok_or(ClipperError::NotInitialized)?;

    // Capture peer addresses NOW before mDNS can expire during pairing flow
    let peer_addresses = {
        let discovered = state.discovered_peers.read().await;
        discovered
            .iter()
            .find(|p| p.peer_id == peer_id)
            .map(|p| p.addresses.clone())
            .unwrap_or_default()
    };

    // Create pairing session with cached addresses
    let session_id = uuid::Uuid::new_v4().to_string();
    let session = PairingSession::new(session_id.clone(), peer_id.clone(), true)
        .with_peer_addresses(peer_addresses);

    {
        let mut sessions = state.pairing_sessions.write().await;
        sessions.push(session);
    }

    let request = crate::network::PairingRequest {
        session_id: session_id.clone(), // Include session_id so responder uses the same one
        device_name: identity.device_name.clone(),
        device_id: identity.device_id.clone(),
        public_key: identity.public_key.clone(),
    };

    let message = crate::network::ProtocolMessage::Pairing(
        crate::network::protocol::PairingMessage::Request(request),
    );

    tx.send(NetworkCommand::SendPairingRequest {
        peer_id,
        message: message.to_bytes().unwrap_or_default(),
    })
    .await
    .map_err(|_| ClipperError::ChannelSend)?;

    Ok(session_id)
}

#[tauri::command]
pub async fn respond_to_pairing(
    state: State<'_, AppState>,
    session_id: String,
    accept: bool,
) -> Result<Option<String>> {
    let peer_id: String;
    let pin_result: Option<String>;

    {
        let mut sessions = state.pairing_sessions.write().await;

        if let Some(session) = sessions.iter_mut().find(|s| s.session_id == session_id) {
            // Guard against duplicate calls - if already processed, return existing PIN
            if session.state == PairingState::AwaitingPinConfirmation {
                #[cfg(target_os = "android")]
                crate::android_bridge::cancel_pairing_notification(&session_id);
                tracing::debug!("respond_to_pairing called again for already-accepted session, returning existing PIN");
                return Ok(session.pin.clone());
            }
            if matches!(
                session.state,
                PairingState::Failed(_)
                    | PairingState::Completed
                    | PairingState::AwaitingPeerConfirmation
            ) {
                tracing::debug!(
                    "respond_to_pairing called for session in terminal state: {:?}",
                    session.state
                );
                return Err(ClipperError::Pairing(
                    "Session already processed".into(),
                ));
            }

            peer_id = session.peer_id.clone();

            if accept {
                // Generate PIN
                let pin = generate_pin();
                session.pin = Some(pin.clone());
                session.state = PairingState::AwaitingPinConfirmation;
                pin_result = Some(pin);
                tracing::debug!("Generated PIN for session {}, peer {}", session_id, peer_id);
            } else {
                session.state = PairingState::Failed("User rejected".into());
                pin_result = None;
            }
        } else {
            return Err(ClipperError::Pairing("Session not found".into()));
        }
    }

    #[cfg(target_os = "android")]
    crate::android_bridge::cancel_pairing_notification(&session_id);

    // Send the response via network (outside the lock)
    let tx = state.network_command_tx.read().await;
    if let Some(tx) = tx.as_ref() {
        if accept {
            if let Some(ref pin) = pin_result {
                // Get device identity for the challenge (includes our public key for ECDH)
                let device_identity = state.device_identity.read().await;
                let identity = device_identity
                    .as_ref()
                    .ok_or(ClipperError::NotInitialized)?;

                if tx
                    .send(NetworkCommand::SendPairingChallenge {
                        peer_id,
                        session_id: session_id.clone(),
                        pin: pin.clone(),
                        device_name: identity.device_name.clone(),
                        public_key: identity.public_key.clone(), // Our X25519 public key for ECDH
                    })
                    .await
                    .is_err()
                {
                    // Rollback session state on network failure
                    let mut sessions = state.pairing_sessions.write().await;
                    if let Some(session) = sessions.iter_mut().find(|s| s.session_id == session_id)
                    {
                        session.state = PairingState::Initiated;
                        session.pin = None;
                        tracing::warn!(
                            "Rolled back session {} after network send failure",
                            session_id
                        );
                    }
                    return Err(ClipperError::ChannelSend);
                }
            }
        } else {
            // For reject, failure to send is less critical - session is already marked failed
            let _ = tx
                .send(NetworkCommand::RejectPairing {
                    peer_id,
                    session_id,
                })
                .await;
        }
    }

    Ok(pin_result)
}

#[tauri::command]
pub async fn confirm_pairing(
    state: State<'_, AppState>,
    session_id: String,
    pin: String,
) -> Result<bool> {
    let peer_id: String;
    let is_initiator: bool;

    {
        let mut sessions = state.pairing_sessions.write().await;

        if let Some(session) = sessions.iter_mut().find(|s| s.session_id == session_id) {
            if session.pin.as_ref() != Some(&pin) {
                session.state = PairingState::Failed("Invalid PIN".into());
                return Ok(false);
            }

            peer_id = session.peer_id.clone();
            is_initiator = session.is_initiator;
            session.state = PairingState::AwaitingPeerConfirmation;
        } else {
            return Err(ClipperError::Pairing("Session not found".into()));
        }
    }

    if is_initiator {
        // Initiator: Send confirmation to responder
        // The actual derivation happens in lib.rs when handling PairingComplete
        let device_identity = state.device_identity.read().await;
        let identity = device_identity
            .as_ref()
            .ok_or(ClipperError::NotInitialized)?;

        tracing::debug!(
            "Initiator confirmed PIN, sending confirm to peer {}",
            peer_id
        );

        let tx = state.network_command_tx.read().await;
        if let Some(tx) = tx.as_ref() {
            tx.send(NetworkCommand::SendPairingConfirm {
                peer_id: peer_id.clone(),
                session_id: session_id.clone(),
                success: true,
                device_name: identity.device_name.clone(),
            })
            .await
            .map_err(|_| ClipperError::ChannelSend)?;
        }

        // Note: Don't add to paired peers yet - wait for confirmation response
        // The PairingComplete event will be emitted when we receive the ack from responder

        Ok(true)
    } else {
        // Responder: Just mark as locally confirmed.
        // The actual completion happens when we receive the PairingConfirm from the initiator
        // via the network. The NetworkManager will emit PairingComplete when that happens.
        // At that point, responder will also derive shared secret via ECDH.
        tracing::debug!("Responder confirmed PIN locally, waiting for initiator's confirmation");
        Ok(true)
    }
}

#[tauri::command]
pub async fn cancel_pairing(state: State<'_, AppState>, session_id: String) -> Result<()> {
    let peer_id = {
        let mut sessions = state.pairing_sessions.write().await;
        let peer_id = sessions
            .iter()
            .find(|s| s.session_id == session_id)
            .map(|s| s.peer_id.clone());
        sessions.retain(|s| s.session_id != session_id);
        peer_id
    };
    #[cfg(target_os = "android")]
    crate::android_bridge::cancel_pairing_notification(&session_id);
    if let Some(peer_id) = peer_id {
        if let Some(tx) = state.network_command_tx.read().await.as_ref() {
            let _ = tx
                .send(NetworkCommand::CancelPairing {
                    peer_id,
                    session_id,
                })
                .await;
        }
    }
    Ok(())
}

/// Generate a single-use internet invite code (`CLP1-...`) valid for 15 minutes.
#[tauri::command]
pub async fn create_pairing_invite(state: State<'_, AppState>) -> Result<String> {
    let tx = state
        .network_command_tx
        .read()
        .await
        .clone()
        .ok_or_else(|| ClipperError::Network("NETWORK_NOT_RUNNING".into()))?;
    let (reply, rx) = tokio::sync::oneshot::channel();
    tx.send(NetworkCommand::CreatePairingInvite { reply })
        .await
        .map_err(|_| ClipperError::ChannelSend)?;
    rx.await
        .map_err(|_| ClipperError::ChannelReceive)?
        .map_err(ClipperError::Pairing)
}

/// Pair with a remote device using a one-time `CLP1-...` invite code over iroh.
#[tauri::command]
pub async fn join_pairing_invite(
    state: State<'_, AppState>,
    code: String,
) -> Result<PairedPeer> {
    use chrono::Utc;

    let (host_id, token) =
        crate::network::decode_invite_code(&code).map_err(ClipperError::InvalidInput)?;
    let host_peer_id = host_id.to_string();

    if let Some(ref local_id) = *state.endpoint_id.read().await {
        if local_id == &host_peer_id {
            return Err(ClipperError::InvalidInput("INVITE_SELF".into()));
        }
    }
    if state.is_peer_paired(&host_peer_id).await {
        return Err(ClipperError::AlreadyPaired(host_peer_id));
    }

    let (device_name, public_key, private_key) = {
        let id = state.device_identity.read().await;
        let identity = id.as_ref().ok_or(ClipperError::NotInitialized)?;
        let privkey = identity
            .private_key
            .clone()
            .ok_or(ClipperError::NotInitialized)?;
        (
            identity.device_name.clone(),
            identity.public_key.clone(),
            privkey,
        )
    };

    let tx = state
        .network_command_tx
        .read()
        .await
        .clone()
        .ok_or_else(|| ClipperError::Network("NETWORK_NOT_RUNNING".into()))?;
    let (reply, rx) = tokio::sync::oneshot::channel();
    tx.send(NetworkCommand::JoinPairingInvite {
        host_id,
        token,
        device_name,
        public_key,
        reply,
    })
    .await
    .map_err(|_| ClipperError::ChannelSend)?;

    let resp = rx
        .await
        .map_err(|_| ClipperError::ChannelReceive)?
        .map_err(ClipperError::Pairing)?;

    if resp.public_key.len() != 32 {
        return Err(ClipperError::Pairing("INVITE_CORRUPTED".into()));
    }
    let shared_secret = crate::security::derive_shared_secret(&private_key, &resp.public_key)?;
    let host_name = if resp.device_name.trim().is_empty() {
        "Unknown Device".to_string()
    } else {
        resp.device_name.trim().to_string()
    };

    let paired_peer = PairedPeer {
        peer_id: host_peer_id.clone(),
        device_name: host_name.clone(),
        shared_secret,
        paired_at: Utc::now(),
        last_seen: Some(Utc::now()),
        last_known_addresses: Vec::new(),
    };

    {
        let mut peers = state.paired_peers.write().await;
        if let Some(existing) = peers.iter_mut().find(|p| p.peer_id == host_peer_id) {
            *existing = paired_peer.clone();
        } else {
            peers.push(paired_peer.clone());
        }
    }
    state.flush_paired_peers().await?;

    {
        let mut discovered = state.discovered_peers.write().await;
        discovered.retain(|p| p.peer_id != host_peer_id);
    }

    let _ = tx
        .send(NetworkCommand::AddTrustedPeer {
            peer_id: host_peer_id.clone(),
        })
        .await;

    crate::tray::refresh_tray_global();
    crate::notify_online_peers_changed(&state).await;

    Ok(paired_peer)
}

// Clipboard operations
#[tauri::command]
pub async fn get_clipboard_history(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<ClipboardEntry>> {
    let history = state.clipboard_history.read().await;
    let limit = limit.unwrap_or(50);
    Ok(history.iter().take(limit).cloned().collect())
}

#[tauri::command]
pub async fn set_clipboard(content: String) -> Result<()> {
    crate::clipboard::monitor::set_clipboard_content(&content)
        .map_err(ClipperError::Clipboard)
}

async fn enqueue_copied_history_content(
    state: &AppState,
    content: crate::clipboard::ClipContent,
) {
    let should_sync = match &content {
        crate::clipboard::ClipContent::Text(_) => true,
        crate::clipboard::ClipContent::Image(_) => state.settings.read().await.sync_images,
    };
    if !should_sync {
        return;
    }
    if let Some(tx) = state.clipboard_tx.read().await.clone() {
        let _ = tx
            .send(crate::clipboard::ClipboardChange::local(content))
            .await;
    }
}

pub(crate) async fn copy_history_entry_inner(state: &AppState, id: &str) -> Result<()> {
    let entry = {
        let history = state.clipboard_history.read().await;
        history
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| ClipperError::InvalidInput("Unknown history entry".into()))?
    };
    let content = match entry.content_type {
        None => crate::clipboard::ClipContent::Text(entry.content),
        Some(_) => state.cached_image(&entry.content_hash).await.ok_or_else(|| {
            ClipperError::InvalidInput("This image is no longer available to copy".into())
        })?,
    };
    if let Some(monitor) = state.clipboard_monitor.read().await.clone() {
        monitor.set_last_hash(content.hash()).await;
    }
    #[cfg(target_os = "android")]
    if crate::android_bridge::is_connected() {
        let ok = match &content {
            crate::clipboard::ClipContent::Text(t) => crate::android_bridge::write_clipboard(t),
            crate::clipboard::ClipContent::Image(img) => crate::android_bridge::write_image(img),
        };
        if ok {
            enqueue_copied_history_content(state, content).await;
            return Ok(());
        }
    }
    crate::clipboard::monitor::set_clipboard(&content).map_err(ClipperError::Clipboard)?;
    enqueue_copied_history_content(state, content).await;
    Ok(())
}

/// Copies a history entry back to the clipboard. Text is always available; an
/// image only while it is still in the in-memory image cache.
#[tauri::command]
pub async fn copy_history_entry(
    state: State<'_, AppState>,
    id: String,
) -> Result<()> {
    copy_history_entry_inner(&state, &id).await
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryImagePreview {
    pub data_url: String,
    pub is_full_res: bool,
}

/// Returns an image preview data URL for a history entry (full resolution from
/// memory cache if still available, otherwise falling back to its stored thumbnail).
#[tauri::command]
pub async fn get_history_image(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<HistoryImagePreview>> {
    let entry = {
        let history = state.clipboard_history.read().await;
        history.iter().find(|e| e.id == id).cloned()
    };
    let Some(entry) = entry else {
        return Ok(None);
    };
    if entry.content_type.is_none() {
        return Ok(None);
    }
    if let Some(crate::clipboard::ClipContent::Image(img)) =
        state.cached_image(&entry.content_hash).await
    {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&img.bytes);
        return Ok(Some(HistoryImagePreview {
            data_url: format!("data:{};base64,{b64}", img.mime),
            is_full_res: true,
        }));
    }
    Ok(entry.thumbnail.map(|data_url| HistoryImagePreview {
        data_url,
        is_full_res: false,
    }))
}

#[tauri::command]
pub async fn clear_clipboard_history(state: State<'_, AppState>) -> Result<()> {
    {
        let mut history = state.clipboard_history.write().await;
        history.clear();
    }
    state.clear_images().await;
    // Flush-on-write: persist cleared history to vault immediately
    state.flush_clipboard_history().await?;
    crate::tray::refresh_tray_global();
    Ok(())
}

// Settings
#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings> {
    let settings = state.settings.read().await;
    Ok(settings.clone())
}

#[tauri::command]
pub async fn update_settings(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<()> {
    // Check if device name, remember_unlock, global_shortcut, or history persistence changed
    let (
        old_device_name,
        old_remember,
        old_shortcut,
        old_lock_mode,
        old_pin_hash,
        old_limit,
        old_keep_history,
        old_keep_history_images,
        old_lan_only,
    ) = {
        let current = state.settings.read().await;
        (
            current.device_name.clone(),
            current.remember_unlock,
            current.global_shortcut.clone(),
            current.screen_lock_mode,
            current.screen_lock_pin_hash.clone(),
            current.clipboard_history_limit,
            current.keep_history,
            current.keep_history_images,
            current.lan_only,
        )
    };
    settings.screen_lock_mode = old_lock_mode;
    settings.screen_lock_pin_hash = old_pin_hash;
    let name_changed = old_device_name != settings.device_name;
    let lan_only_changed = old_lan_only != settings.lan_only;

    if settings.global_shortcut != old_shortcut {
        if let Err(e) = crate::apply_global_shortcut(&app_handle, &settings.global_shortcut) {
            let _ = crate::apply_global_shortcut(&app_handle, &old_shortcut);
            return Err(ClipperError::Config(format!(
                "Invalid global shortcut: {}",
                e
            )));
        }
    }

    save_settings(&settings)?;

    // Update state
    {
        let mut current = state.settings.write().await;
        *current = settings.clone();
    }

    if settings.clipboard_history_limit < old_limit {
        {
            let mut history = state.clipboard_history.write().await;
            history.truncate(settings.clipboard_history_limit);
        }
        if let Err(e) = state.flush_clipboard_history().await {
            warn!("Failed to flush truncated clipboard history: {}", e);
        }
        crate::tray::refresh_tray_global();
    }

    let was_persisting = old_keep_history && old_keep_history_images;
    let now_persisting = settings.keep_history && settings.keep_history_images;
    if !now_persisting && was_persisting {
        match tokio::task::spawn_blocking(crate::vault::image_store::clear_all_images).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => warn!("Failed to clear persisted history images: {}", e),
            Err(e) => warn!("Failed to join history image clear task: {}", e),
        }
    } else if now_persisting && !was_persisting {
        state.persist_cached_history_images().await;
        state.reconcile_persisted_images().await;
    } else if now_persisting && settings.clipboard_history_limit < old_limit {
        state.reconcile_persisted_images().await;
    }

    #[cfg(target_os = "android")]
    crate::android_bridge::send_config(&settings);

    crate::apply_window_theme(&app_handle, &settings.theme);

    crate::tray::refresh_tray_global();

    if !settings.drop_window_enabled {
        crate::drop_window::hide_drop_window(&app_handle);
    } else {
        crate::drop_window::notify_state_changed(&app_handle);
    }

    let device_method = load_auth_method().ok().flatten() == Some(AuthMethod::Device);
    if settings.remember_unlock != old_remember && !device_method {
        if settings.remember_unlock {
            if let Some(ref m) = *state.vault_manager.read().await {
                crate::vault::device_key::remember(&app_handle, m).await;
            }
        } else {
            crate::vault::device_key::forget(&app_handle).await;
        }
    }

    // If device name changed, broadcast the new name to all peers
    if name_changed {
        debug!(
            "Device name changed from '{}' to '{}', broadcasting update",
            old_device_name, settings.device_name
        );

        // Update the device identity in memory
        {
            let mut identity = state.device_identity.write().await;
            if let Some(ref mut id) = *identity {
                id.device_name = settings.device_name.clone();
            }
        }

        // Flush-on-write: persist identity to vault immediately
        if let Err(e) = state.flush_device_identity().await {
            warn!("Failed to flush device identity to vault: {}", e);
        }

        // Broadcast the name change to all peers
        let tx = state.network_command_tx.read().await;
        if let Some(tx) = tx.as_ref() {
            let _ = tx
                .send(NetworkCommand::AnnounceDeviceName {
                    device_name: settings.device_name,
                })
                .await;
        }
    }

    if lan_only_changed {
        let running_tx = state.network_command_tx.write().await.take();
        if let Some(tx) = running_tx {
            info!(
                "lan_only changed ({} -> {}); restarting network services",
                old_lan_only, settings.lan_only
            );
            let _ = tx.send(NetworkCommand::Shutdown).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(monitor) = state.clipboard_monitor.write().await.take() {
                monitor.stop().await;
            }
            state.clipboard_tx.write().await.take();
            state.ready_peers.write().await.clear();
            state.peer_connection_types.write().await.clear();
            *state.endpoint_id.write().await = None;
            crate::mark_services_stopped();
            crate::notify_online_peers_changed(&state).await;
            if let Err(e) = crate::start_network_services().await {
                tracing::error!("Failed to restart network services after lan_only change: {}", e);
            }
        }
    }

    Ok(())
}

#[tauri::command]
pub async fn get_device_info(state: State<'_, AppState>) -> Result<DeviceInfo> {
    let identity = state.device_identity.read().await;

    if let Some(ref id) = *identity {
        #[cfg(target_os = "android")]
        let live_updates_supported = crate::android_bridge::supports_live_updates();
        #[cfg(not(target_os = "android"))]
        let live_updates_supported = false;

        let peer_id = state.endpoint_id.read().await.clone();
        Ok(DeviceInfo {
            device_id: id.device_id.clone(),
            peer_id,
            live_updates_supported,
        })
    } else {
        Err(ClipperError::NotInitialized)
    }
}

// Get active pairing sessions
#[tauri::command]
pub async fn get_pairing_sessions(state: State<'_, AppState>) -> Result<Vec<PairingSession>> {
    let sessions = state.pairing_sessions.read().await;
    Ok(sessions
        .iter()
        .filter(|s| !s.is_expired())
        .cloned()
        .collect())
}

// ============================================================================
// Vault Commands - Secure storage authentication and management
// ============================================================================

use crate::vault::{
    delete_auth_method, load_auth_method, save_auth_method, AuthMethod, VaultManager, VaultStatus,
};
use tauri::Emitter;
use tauri_plugin_clipper_secret::{ClipperSecretExt, SecretStorageStatus};

/// Get the current vault status.
///
/// Returns whether the vault is:
/// - NotSetup: First-time user, needs onboarding
/// - Locked: Vault exists but requires PIN to unlock
/// - Unlocked: Vault is open and data is accessible
#[tauri::command]
pub async fn get_vault_status(state: State<'_, AppState>) -> Result<VaultStatus> {
    // The launch may still be unlocking with the device key.
    crate::wait_until_initialized().await;

    // First check if vault file exists
    let vault_exists = VaultManager::exists().unwrap_or(false);

    if !vault_exists {
        // No vault file - user needs to set up
        let mut status = state.vault_status.write().await;
        *status = VaultStatus::NotSetup;
        return Ok(VaultStatus::NotSetup);
    }

    // Vault exists. If it is open, the window may still be locked.
    let open = state
        .vault_manager
        .read()
        .await
        .as_ref()
        .is_some_and(|m| m.is_open());
    if open {
        Ok(*state.vault_status.read().await)
    } else {
        Ok(VaultStatus::Locked)
    }
}

/// Check if secure storage (biometric/keyring) is available on this device.
///
/// Returns status including:
/// - Whether available
/// - Which method (AndroidBiometric, IOSBiometric, MacOSKeychain, etc.)
/// - Why unavailable (if not available)
#[tauri::command]
pub async fn check_secret_storage_availability(
    app_handle: AppHandle,
) -> Result<SecretStorageStatus> {
    app_handle
        .clipper_secret()
        .check_availability()
        .map_err(|e| ClipperError::SecureStorage(e.to_string()))
}

/// Get the auth method used for the current vault (if any).
///
/// Returns `None` if no vault is set up.
#[tauri::command]
pub async fn get_vault_auth_method() -> Result<Option<AuthMethod>> {
    if !VaultManager::exists()? {
        return Ok(None);
    }
    load_auth_method()
}

/// Set up a new vault without a PIN: a random key kept in the OS keychain or
/// the Android Keystore. The device's own lock protects it, and the app
/// unlocks itself at every launch.
#[tauri::command]
pub async fn setup_vault_with_device_key(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    device_name: String,
) -> Result<()> {
    info!("Setting up vault with a device key for device: {}", device_name);

    let mut manager = VaultManager::new();
    manager.create_with_random_key()?;
    if let Err(e) = crate::vault::device_key::store_required(&app_handle, &manager).await {
        // Without the kept key this vault could never be opened again.
        let _ = manager.destroy();
        return Err(ClipperError::SecureStorage(format!(
            "Could not keep the key in secure storage: {}",
            e
        )));
    }

    let identity = crate::security::generate_device_identity(&device_name);
    manager.set_device_identity(&identity)?;
    let secret_key = iroh::SecretKey::generate().to_bytes();
    manager.set_iroh_secret_key(secret_key)?;
    manager.flush()?;
    save_auth_method(AuthMethod::Device)?;

    {
        let mut settings = state.settings.write().await;
        settings.device_name = device_name;
        settings.auth_method = Some("device".to_string());
        settings.remember_unlock = true;
        settings.auto_lock_minutes = 0;
        save_settings(&settings)?;
    }

    finish_unlock(&state, manager).await;
    info!("Vault setup with device key completed");
    Ok(())
}

/// Set up a new vault with secure storage (biometric/keyring).
///
/// Generates a random 256-bit key and stores it in platform secure storage.
/// On mobile, this triggers a biometric prompt.
///
/// # Arguments
/// * `device_name` - The user's chosen device name
#[tauri::command]
pub async fn setup_vault_with_secure_storage(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    device_name: String,
) -> Result<()> {
    info!(
        "Setting up vault with secure storage for device: {}",
        device_name
    );

    // Create the vault with random key stored in secure storage
    let mut manager = VaultManager::new();
    manager.create_with_secure_storage(&app_handle).await?;

    // Create device identity with X25519 keypair for ECDH
    let identity = crate::security::generate_device_identity(&device_name);
    manager.set_device_identity(&identity)?;

    // Generate and store iroh secret key
    let secret_key = iroh::SecretKey::generate().to_bytes();
    manager.set_iroh_secret_key(secret_key)?;

    // Flush to ensure data is persisted
    manager.flush()?;

    // Save auth method to disk
    save_auth_method(AuthMethod::SecureStorage)?;

    remember_if_enabled(&app_handle, &state, &manager).await;

    // Update app state
    {
        let mut vault_manager = state.vault_manager.write().await;
        *vault_manager = Some(manager);
    }
    {
        let mut vault_status = state.vault_status.write().await;
        *vault_status = VaultStatus::Unlocked;
    }
    {
        let mut device_identity = state.device_identity.write().await;
        *device_identity = Some(identity);
    }

    // Update settings
    {
        let mut settings = state.settings.write().await;
        settings.device_name = device_name;
        settings.auth_method = Some("secure_storage".to_string());
        save_settings(&settings)?;
    }

    // Start network and clipboard services BEFORE emitting event
    if let Err(e) = crate::start_network_services().await {
        tracing::error!("Failed to start network services: {}", e);
    }

    // Emit vault status change AFTER network is ready
    let _ = app_handle.emit("vault-status", VaultStatus::Unlocked);
    crate::tray::refresh_tray_global();

    info!("Vault setup with secure storage completed");
    Ok(())
}

/// Set up a new vault with PIN-based authentication.
///
/// The encryption key is derived from the PIN via Argon2id.
///
/// # Arguments
/// * `device_name` - The user's chosen device name
/// * `pin` - The user's chosen PIN (4-8 digits)
#[tauri::command]
pub async fn setup_vault_with_pin(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    device_name: String,
    pin: String,
) -> Result<()> {
    // Validate PIN length (4-8 digits)
    if pin.len() < 4 || pin.len() > 8 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(ClipperError::InvalidInput(
            "PIN must be 4-8 digits".into(),
        ));
    }

    info!("Setting up vault with PIN for device: {}", device_name);

    // Create the vault with PIN-derived key
    let mut manager = VaultManager::new();
    manager.create_with_pin(&pin)?;

    // Create device identity with X25519 keypair for ECDH
    let identity = crate::security::generate_device_identity(&device_name);
    manager.set_device_identity(&identity)?;

    // Generate and store iroh secret key
    let secret_key = iroh::SecretKey::generate().to_bytes();
    manager.set_iroh_secret_key(secret_key)?;

    // Flush to ensure data is persisted
    manager.flush()?;

    // Save auth method to disk
    save_auth_method(AuthMethod::Pin)?;

    remember_if_enabled(&app_handle, &state, &manager).await;

    // Update app state
    {
        let mut vault_manager = state.vault_manager.write().await;
        *vault_manager = Some(manager);
    }
    {
        let mut vault_status = state.vault_status.write().await;
        *vault_status = VaultStatus::Unlocked;
    }
    {
        let mut device_identity = state.device_identity.write().await;
        *device_identity = Some(identity);
    }

    // Update settings
    {
        let mut settings = state.settings.write().await;
        settings.device_name = device_name;
        settings.auth_method = Some("pin".to_string());
        save_settings(&settings)?;
    }

    // Start network and clipboard services BEFORE emitting event
    if let Err(e) = crate::start_network_services().await {
        tracing::error!("Failed to start network services: {}", e);
    }

    // Emit vault status change AFTER network is ready
    let _ = app_handle.emit("vault-status", VaultStatus::Unlocked);
    crate::tray::refresh_tray_global();

    info!("Vault setup with PIN completed");
    Ok(())
}

/// Set up a new vault with secure storage + PIN (desktop only).
///
/// This provides 2-factor security:
/// - Factor 1: Physical access to device with keychain
/// - Factor 2: Knowledge of PIN
///
/// The encryption key is:
/// 1. Randomly generated (256-bit)
/// 2. Encrypted with a PIN-derived key (Argon2id)
/// 3. Stored in the OS keychain
///
/// # Arguments
/// * `device_name` - The user's chosen device name
/// * `pin` - The user's chosen PIN (4-8 digits)
#[cfg(desktop)]
#[tauri::command]
pub async fn setup_vault_with_secure_storage_and_pin(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    device_name: String,
    pin: String,
) -> Result<()> {
    // Validate PIN length (4-8 digits)
    if pin.len() < 4 || pin.len() > 8 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(ClipperError::InvalidInput(
            "PIN must be 4-8 digits".into(),
        ));
    }

    info!(
        "Setting up vault with secure storage + PIN for device: {}",
        device_name
    );

    // Create the vault with keychain + PIN
    let mut manager = VaultManager::new();
    manager
        .create_with_secure_storage_and_pin(&app_handle, &pin)
        .await?;

    // Create device identity with X25519 keypair for ECDH
    let identity = crate::security::generate_device_identity(&device_name);
    manager.set_device_identity(&identity)?;

    // Generate and store iroh secret key
    let secret_key = iroh::SecretKey::generate().to_bytes();
    manager.set_iroh_secret_key(secret_key)?;

    // Flush to ensure data is persisted
    manager.flush()?;

    // Save auth method to disk
    save_auth_method(AuthMethod::SecureStorageWithPin)?;

    remember_if_enabled(&app_handle, &state, &manager).await;

    // Update app state
    {
        let mut vault_manager = state.vault_manager.write().await;
        *vault_manager = Some(manager);
    }
    {
        let mut vault_status = state.vault_status.write().await;
        *vault_status = VaultStatus::Unlocked;
    }
    {
        let mut device_identity = state.device_identity.write().await;
        *device_identity = Some(identity);
    }

    // Update settings
    {
        let mut settings = state.settings.write().await;
        settings.device_name = device_name;
        settings.auth_method = Some("secure_storage_with_pin".to_string());
        save_settings(&settings)?;
    }

    // Start network and clipboard services BEFORE emitting event
    if let Err(e) = crate::start_network_services().await {
        tracing::error!("Failed to start network services: {}", e);
    }

    // Emit vault status change AFTER network is ready
    let _ = app_handle.emit("vault-status", VaultStatus::Unlocked);
    crate::tray::refresh_tray_global();

    info!("Vault setup with secure storage + PIN completed");
    Ok(())
}

/// Unlock with the stored auth method: PIN, keychain/biometric, or both.
///
/// If the vault is already open (only the window was locked), this just checks
/// the credentials and shows the window again: sync never stopped. Otherwise it
/// opens the vault, loads its data and starts network/clipboard services.
#[tauri::command]
pub async fn unlock_vault(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    pin: Option<String>,
) -> Result<()> {
    info!("Attempting to unlock vault");

    let auth_method = load_auth_method()?.ok_or_else(|| {
        ClipperError::Storage("No auth method configured - vault may be corrupted".into())
    })?;

    let already_open = state
        .vault_manager
        .read()
        .await
        .as_ref()
        .is_some_and(|m| m.is_open());

    if already_open {
        let (mode, pin_hash, language) = {
            let s = state.settings.read().await;
            (
                s.screen_lock_mode,
                s.screen_lock_pin_hash.clone(),
                s.language.clone(),
            )
        };
        if mode != ScreenLockMode::Off {
            match mode {
                ScreenLockMode::Off => unreachable!(),
                ScreenLockMode::Pin => {
                    let pin = pin.ok_or_else(|| {
                        ClipperError::InvalidInput("PIN is required".into())
                    })?;
                    let stored_hash = pin_hash.ok_or_else(|| {
                        ClipperError::Storage("Screen lock PIN hash missing".into())
                    })?;
                    let valid = tauri::async_runtime::spawn_blocking(move || {
                        crate::screen_lock::verify_pin(&pin, &stored_hash)
                    })
                    .await
                    .map_err(|e| {
                        ClipperError::Storage(format!("PIN verification task failed: {}", e))
                    })?;
                    if !valid {
                        return Err(ClipperError::InvalidPin);
                    }
                }
                ScreenLockMode::Biometric => {
                    let reason = if language == "ru" {
                        "Разблокировать Clipper"
                    } else {
                        "Unlock Clipper"
                    };
                    crate::screen_lock::authenticate_biometric(reason)
                        .await
                        .map_err(ClipperError::SecureStorage)?;
                }
            }
            *state.vault_status.write().await = VaultStatus::Unlocked;
            crate::mark_window_active();
            let _ = app_handle.emit("vault-status", VaultStatus::Unlocked);
            crate::tray::refresh_tray_global();
            info!("Window unlocked");
            return Ok(());
        }
    }

    let mut manager = VaultManager::new();
    open_with_auth(&app_handle, &mut manager, auth_method, pin).await?;

    if already_open {
        drop(manager);
        *state.vault_status.write().await = VaultStatus::Unlocked;
        crate::mark_window_active();
        let _ = app_handle.emit("vault-status", VaultStatus::Unlocked);
        crate::tray::refresh_tray_global();
        info!("Window unlocked");
        return Ok(());
    }

    remember_if_enabled(&app_handle, &state, &manager).await;
    finish_unlock(&state, manager).await;
    crate::mark_window_active();
    crate::tray::refresh_tray_global();
    info!("Vault unlocked successfully");
    Ok(())
}

/// Opens `manager` with the user's credentials for `auth_method`.
async fn open_with_auth(
    app_handle: &AppHandle,
    manager: &mut VaultManager,
    auth_method: AuthMethod,
    pin: Option<String>,
) -> Result<()> {
    match auth_method {
        AuthMethod::SecureStorage => {
            info!("Unlocking with secure storage");
            manager.open_with_secure_storage(app_handle).await
        }
        AuthMethod::Pin => {
            let pin = pin.ok_or_else(|| {
                ClipperError::InvalidInput("PIN required for PIN-based vault".into())
            })?;
            info!("Unlocking with PIN");
            // Argon2id takes a moment; keep it off the async workers.
            let opened = tauri::async_runtime::spawn_blocking(move || {
                let mut m = VaultManager::new();
                m.open_with_pin(&pin).map(|()| m)
            })
            .await
            .map_err(|e| ClipperError::Storage(format!("Unlock task failed: {}", e)))??;
            *manager = opened;
            Ok(())
        }
        #[cfg(desktop)]
        AuthMethod::SecureStorageWithPin => {
            let pin = pin.ok_or_else(|| {
                ClipperError::InvalidInput("PIN required for secure storage + PIN vault".into())
            })?;
            info!("Unlocking with secure storage + PIN");
            manager
                .open_with_secure_storage_and_pin(app_handle, &pin)
                .await
        }
        AuthMethod::Device => {
            info!("Unlocking with the device key");
            *manager = crate::vault::device_key::open(app_handle).await.ok_or_else(|| {
                ClipperError::SecureStorage("The device key is missing from secure storage".into())
            })?;
            Ok(())
        }
    }
}

/// Loads an opened vault into app state, starts network/clipboard services and
/// tells the window. Used by `unlock_vault` and by the unlock at launch.
pub(crate) async fn finish_unlock(state: &AppState, mut manager: VaultManager) {
    if let Ok(None) = manager.get_iroh_secret_key() {
        info!("Migrating vault: generating fresh iroh secret key");
        let secret_key = iroh::SecretKey::generate().to_bytes();
        if let Err(e) = manager.set_iroh_secret_key(secret_key) {
            warn!("Failed to store migrated iroh secret key: {}", e);
        } else if let Err(e) = manager.flush() {
            warn!("Failed to flush migrated iroh secret key: {}", e);
        }
    }
    if let Ok(Some(identity)) = manager.get_device_identity() {
        *state.device_identity.write().await = Some(identity);
    }
    let mut pruned_legacy_count = 0usize;
    if let Ok(peers) = manager.get_paired_peers() {
        let before = peers.len();
        let valid: Vec<PairedPeer> = peers
            .into_iter()
            .filter(|p| crate::network::is_valid_endpoint_id(&p.peer_id))
            .collect();
        pruned_legacy_count = before - valid.len();
        *state.paired_peers.write().await = valid;
    }
    if let Ok(history) = manager.get_clipboard_history() {
        *state.clipboard_history.write().await = history;
    }
    *state.vault_manager.write().await = Some(manager);
    *state.vault_status.write().await = VaultStatus::Unlocked;
    if pruned_legacy_count > 0 {
        info!(
            "Pruned {} legacy libp2p paired peer(s) during iroh migration",
            pruned_legacy_count
        );
        if let Err(e) = state.flush_paired_peers().await {
            warn!("Failed to flush paired peers after legacy migration: {}", e);
        }
        crate::sync_core::emit(
            "legacy-peers-migrated",
            serde_json::json!({ "count": pruned_legacy_count }),
        );
    }
    state.reconcile_persisted_images().await;

    // Start network and clipboard services BEFORE emitting the event
    if let Err(e) = crate::start_network_services().await {
        tracing::error!("Failed to start network services: {}", e);
    }
    crate::sync_core::emit("vault-status", VaultStatus::Unlocked);
    crate::tray::refresh_tray_global();
    crate::notify_online_peers_changed(state).await;
}

/// Keeps the vault key as the device unlock key when the setting allows it.
async fn remember_if_enabled(app_handle: &AppHandle, state: &AppState, manager: &VaultManager) {
    if state.settings.read().await.remember_unlock {
        crate::vault::device_key::remember(app_handle, manager).await;
    }
}

/// Lock the window. Sync keeps running: the vault stays open, so paired devices
/// keep syncing while the window asks for the PIN.
#[tauri::command]
pub async fn lock_vault(app_handle: AppHandle, state: State<'_, AppState>) -> Result<()> {
    let open = state
        .vault_manager
        .read()
        .await
        .as_ref()
        .is_some_and(|m| m.is_open());
    let has_screen_lock = state.settings.read().await.screen_lock_mode != ScreenLockMode::Off;
    if !open || (!has_screen_lock && load_auth_method()? == Some(AuthMethod::Device)) {
        return Ok(());
    }
    let _ = state.flush_all_to_vault().await;
    *state.vault_status.write().await = VaultStatus::Locked;
    let _ = app_handle.emit("vault-status", VaultStatus::Locked);
    crate::drop_window::hide_drop_window(&app_handle);
    crate::tray::refresh_tray_global();
    info!("Window locked; sync keeps running");
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenLockInfo {
    pub mode: ScreenLockMode,
    pub biometric_available: bool,
}

#[tauri::command]
pub async fn get_screen_lock_info(state: State<'_, AppState>) -> Result<ScreenLockInfo> {
    let mode = state.settings.read().await.screen_lock_mode;
    let biometric_available = crate::screen_lock::is_biometric_available();
    Ok(ScreenLockInfo {
        mode,
        biometric_available,
    })
}

#[tauri::command]
pub async fn configure_screen_lock(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    mode: ScreenLockMode,
    current_pin: Option<String>,
    new_pin: Option<String>,
) -> Result<ScreenLockInfo> {
    let (old_mode, old_pin_hash, language) = {
        let s = state.settings.read().await;
        (
            s.screen_lock_mode,
            s.screen_lock_pin_hash.clone(),
            s.language.clone(),
        )
    };

    let mut already_authed_biometric = false;
    match old_mode {
        ScreenLockMode::Off => {}
        ScreenLockMode::Pin => {
            let pin = current_pin
                .ok_or_else(|| ClipperError::InvalidInput("Current PIN is required".into()))?;
            let stored_hash = old_pin_hash
                .ok_or_else(|| ClipperError::Storage("Screen lock PIN hash missing".into()))?;
            let valid = tauri::async_runtime::spawn_blocking(move || {
                crate::screen_lock::verify_pin(&pin, &stored_hash)
            })
            .await
            .map_err(|e| ClipperError::Storage(format!("PIN verification task failed: {}", e)))?;
            if !valid {
                return Err(ClipperError::InvalidPin);
            }
        }
        ScreenLockMode::Biometric => {
            let reason = if language == "ru" {
                "Подтвердите личность для изменения блокировки экрана"
            } else {
                "Confirm your identity to change screen lock settings"
            };
            crate::screen_lock::authenticate_biometric(reason)
                .await
                .map_err(ClipperError::SecureStorage)?;
            already_authed_biometric = true;
        }
    }

    let new_hash = match mode {
        ScreenLockMode::Off => None,
        ScreenLockMode::Pin => {
            let pin = new_pin
                .ok_or_else(|| ClipperError::InvalidInput("New PIN is required".into()))?;
            let hash =
                tauri::async_runtime::spawn_blocking(move || crate::screen_lock::hash_pin(&pin))
                    .await
                    .map_err(|e| ClipperError::Storage(format!("PIN hashing task failed: {}", e)))?
                    .map_err(ClipperError::InvalidInput)?;
            Some(hash)
        }
        ScreenLockMode::Biometric => {
            if !crate::screen_lock::is_biometric_available() {
                return Err(ClipperError::NotSupported(
                    "Biometric authentication is not available on this device".into(),
                ));
            }
            if !already_authed_biometric {
                let reason = if language == "ru" {
                    "Подтвердите личность для включения биометрической блокировки"
                } else {
                    "Confirm your identity to enable biometric screen lock"
                };
                crate::screen_lock::authenticate_biometric(reason)
                    .await
                    .map_err(ClipperError::SecureStorage)?;
            }
            None
        }
    };

    let updated = {
        let mut s = state.settings.write().await;
        s.screen_lock_mode = mode;
        s.screen_lock_pin_hash = new_hash;
        save_settings(&s)?;
        s.clone()
    };

    let _ = app_handle.emit("settings-changed", &updated);
    crate::tray::refresh_tray_global();

    Ok(ScreenLockInfo {
        mode,
        biometric_available: crate::screen_lock::is_biometric_available(),
    })
}

/// Reset the vault, destroying all encrypted data.
///
/// This is a destructive operation that:
/// 1. Deletes the vault file (vault.enc)
/// 2. Deletes the salt file (salt.bin) for PIN-based vaults
/// 3. Deletes the key from secure storage (if using biometric/keyring)
/// 4. Deletes the auth method config file (auth-method.json)
/// 5. Clears all app state
///
/// After reset, the user must go through onboarding again.
#[tauri::command]
pub async fn reset_vault(app_handle: AppHandle, state: State<'_, AppState>) -> Result<()> {
    warn!("Resetting vault - all encrypted data will be lost!");

    // Delete key from secure storage if it exists (idempotent)
    if let Err(e) = VaultManager::delete_secure_storage_key(&app_handle).await {
        // Log but don't fail - key may not exist if using PIN auth
        debug!("Could not delete secure storage key (may not exist): {}", e);
    }

    crate::vault::device_key::forget(&app_handle).await;

    // Stop sync: the keys it uses are about to be destroyed.
    if let Some(tx) = state.network_command_tx.write().await.take() {
        let _ = tx.send(NetworkCommand::Shutdown).await;
    }
    if let Some(monitor) = state.clipboard_monitor.write().await.take() {
        monitor.stop().await;
    }
    state.clipboard_tx.write().await.take();
    crate::mark_services_stopped();

    // Destroy the vault files
    {
        let mut manager = state.vault_manager.write().await;
        if let Some(ref mut m) = *manager {
            m.destroy()?;
        } else {
            // No manager in memory, create one just to destroy files
            let mut temp_manager = VaultManager::new();
            temp_manager.destroy()?;
        }
        *manager = None;
    }

    // Delete auth method config file
    delete_auth_method()?;

    // Clear app state
    {
        let mut device_identity = state.device_identity.write().await;
        *device_identity = None;
    }
    {
        let mut paired_peers = state.paired_peers.write().await;
        paired_peers.clear();
    }
    state.ready_peers.write().await.clear();
    state.peer_connection_types.write().await.clear();
    *state.endpoint_id.write().await = None;
    {
        let mut clipboard_history = state.clipboard_history.write().await;
        clipboard_history.clear();
    }
    {
        let mut vault_status = state.vault_status.write().await;
        *vault_status = VaultStatus::NotSetup;
    }
    {
        let mut settings = state.settings.write().await;
        if settings.screen_lock_mode != ScreenLockMode::Off
            || settings.screen_lock_pin_hash.is_some()
        {
            settings.screen_lock_mode = ScreenLockMode::Off;
            settings.screen_lock_pin_hash = None;
            let _ = save_settings(&settings);
        }
    }

    // Emit vault status change
    let _ = app_handle.emit("vault-status", VaultStatus::NotSetup);
    crate::tray::refresh_tray_global();
    crate::notify_online_peers_changed(&state).await;

    info!("Vault reset completed");
    Ok(())
}

/// Flush current app state to the vault.
///
/// Saves clipboard history and paired peers to the encrypted vault.
/// With flush-on-write pattern, this is mainly a safety net.
#[tauri::command]
pub async fn flush_vault(state: State<'_, AppState>) -> Result<()> {
    state.flush_all_to_vault().await
}

// ============================================================================
// Share Intent Handling - For Android "share with" functionality
// ============================================================================

/// Result of handling shared content from Android share intent.
/// This is a DTO - the UI decides how to present these values to the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareResult {
    /// Total number of paired peers
    pub total_peers: usize,
    /// Whether the content was added to clipboard history
    pub added_to_history: bool,
    /// Whether the share operation succeeded
    pub success: bool,
}

/// Summary of connection status after ensure_connected() completes.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionSummary {
    /// Total number of paired peers
    pub total_peers: usize,
    /// Whether the reconnection operation succeeded
    pub success: bool,
}

// =============================================================================
// Connection Management
// =============================================================================

/// Ensure all paired peers are connected.
///
/// This function:
/// 1. Guards against concurrent reconnection attempts
/// 2. Dials all paired peers that aren't in ready_peers
/// 3. Waits for all dials to complete or timeout
/// 4. Returns a simple success/total summary
///
/// The function is awaitable - it returns when all dial attempts complete,
/// not fire-and-forget like the old reconnect_peers command.
pub async fn ensure_connected(state: &AppState, timeout: Duration) -> ConnectionSummary {
    // Guard: only one reconnection at a time
    if state.reconnect_in_progress.swap(true, Ordering::SeqCst) {
        // Already reconnecting - wait for it to finish
        let _ = tokio::time::timeout(timeout, state.dials_complete_notify.notified()).await;
        return get_connection_summary(state).await;
    }

    let paired = state.paired_peers.read().await;
    let total_peers = paired.len();

    if total_peers == 0 {
        state.reconnect_in_progress.store(false, Ordering::SeqCst);
        return ConnectionSummary {
            total_peers: 0,
            success: true,
        };
    }

    // Find peers not in ready_peers (need to dial)
    let to_dial: Vec<_> = {
        let ready = state.ready_peers.read().await;
        paired
            .iter()
            .filter(|p| !ready.contains(&p.peer_id))
            .cloned()
            .collect()
    };
    drop(paired); // Release read lock

    if to_dial.is_empty() {
        // All peers already connected
        state.reconnect_in_progress.store(false, Ordering::SeqCst);
        return get_connection_summary(state).await;
    }

    // Collect all disconnected paired peers (iroh dials by EndpointId via mDNS/n0/relay)
    let addresses: Vec<(String, Vec<String>)> = {
        let discovered = state.discovered_peers.read().await;
        to_dial
            .iter()
            .map(|p| {
                let fresh_addrs = discovered
                    .iter()
                    .find(|d| d.peer_id == p.peer_id)
                    .map(|d| d.addresses.clone())
                    .filter(|a| !a.is_empty());
                let addrs = fresh_addrs.unwrap_or_else(|| p.last_known_addresses.clone());
                (p.peer_id.clone(), addrs)
            })
            .collect()
    };

    // Count pending dials (after filtering out peers with no addresses)
    state.pending_dials.store(addresses.len(), Ordering::SeqCst);

    debug!(
        "Dialing {} disconnected peers (timeout: {:?})",
        addresses.len(),
        timeout
    );

    // Trigger dials via network command
    if let Some(tx) = state.network_command_tx.read().await.as_ref() {
        let _ = tx
            .send(NetworkCommand::ReconnectPeers {
                paired_peer_addresses: addresses,
            })
            .await;
    }

    // Wait for all dials to complete OR timeout
    let _ = tokio::time::timeout(timeout, state.dials_complete_notify.notified()).await;

    // Reset pending count and guard
    state.pending_dials.store(0, Ordering::SeqCst);
    state.reconnect_in_progress.store(false, Ordering::SeqCst);

    get_connection_summary(state).await
}

/// Get a summary of current connection status for paired peers.
async fn get_connection_summary(state: &AppState) -> ConnectionSummary {
    let paired = state.paired_peers.read().await;
    let ready = state.ready_peers.read().await;

    // Success if at least one peer is ready, or if there are no paired peers
    let has_ready_peers = paired.iter().any(|p| ready.contains(&p.peer_id));

    ConnectionSummary {
        total_peers: paired.len(),
        success: has_ready_peers || paired.is_empty(),
    }
}

/// Handle shared content received from Android share intent.
///
/// This command is called by the frontend after detecting pending share content
/// via getPendingShare() polling from the clipper-share plugin. It:
/// 1. Verifies the vault is unlocked
/// 2. Ensures paired peers are connected (awaitable, with timeout)
/// 3. Shares the content with all connected paired peers
/// 4. Adds the content to clipboard history
/// 5. Returns honest messaging about delivery status
///
/// # Arguments
/// * `content` - The shared text content
///
/// # Returns
/// * `ShareResult` - Details about the sharing operation
#[tauri::command]
pub async fn handle_shared_content(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    content: String,
) -> Result<ShareResult> {
    info!(
        "Handling shared content from share intent ({} chars)",
        content.len()
    );

    // 1. Check vault is open (a locked window does not matter)
    let open = state
        .vault_manager
        .read()
        .await
        .as_ref()
        .is_some_and(|m| m.is_open());
    if !open {
        return Err(ClipperError::VaultLocked);
    }

    // 2. Check we have paired peers
    let paired_count = state.paired_peers.read().await.len();
    if paired_count == 0 {
        return Err(ClipperError::NoPeersAvailable);
    }

    // 3. Ensure connected (awaitable, 3s timeout)
    // This dials disconnected peers and waits for connections to establish
    let summary = ensure_connected(&state, Duration::from_secs(3)).await;

    info!(
        "Connection summary: {} peers, success={}",
        summary.total_peers, summary.success
    );

    // 4. Share the content using existing share_clipboard_content logic
    // This handles encryption, broadcast, and history
    share_clipboard_content(app_handle.clone(), state.clone(), content).await?;

    // 5. Return DTO - UI decides how to present this to user
    Ok(ShareResult {
        total_peers: summary.total_peers,
        added_to_history: true,
        success: summary.success,
    })
}

/// Refresh connections to all paired peers.
///
/// This is an awaitable command that can be called from the UI refresh button.
/// It triggers reconnection to disconnected peers and waits for completion.
#[tauri::command]
pub async fn refresh_connections(state: State<'_, AppState>) -> Result<ConnectionSummary> {
    info!("Manual refresh connections requested");
    Ok(ensure_connected(&state, Duration::from_secs(5)).await)
}

/// Result of a discovery refresh operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryRefreshResult {
    pub discovered_peers: Vec<DiscoveredPeer>,
    pub paired_count: usize,
    pub connections_healthy: bool,
}

/// Refresh discovery: sync frontend with backend's discovered peers,
/// dial unconnected peers for name resolution, and reconnect paired peers.
#[tauri::command]
pub async fn refresh_discovery(state: State<'_, AppState>) -> Result<DiscoveryRefreshResult> {
    info!("Manual discovery refresh requested");

    // 1. Send GetPeers to re-emit discovered peers and dial unconnected ones.
    //    Note: GetPeers is processed async by the swarm task — discovered_peers
    //    may not reflect newly dialed peers yet. The 3s ensure_connected wait
    //    gives events time to propagate, and the frontend event listener also
    //    updates incrementally as PeerDiscovered events arrive.
    let tx = state.network_command_tx.read().await;
    if let Some(tx) = tx.as_ref() {
        tx.send(NetworkCommand::GetPeers)
            .await
            .map_err(|e| ClipperError::Network(format!("Failed to send GetPeers: {}", e)))?;
    }
    drop(tx);

    // 2. Reconnect paired peers (3s timeout — shorter than full refresh since
    //    this is primarily a discovery operation)
    let summary = ensure_connected(&state, Duration::from_secs(3)).await;

    // 3. Return filtered discovered peers (exclude already-paired peers)
    let discovered = state.discovered_peers.read().await;
    let paired = state.paired_peers.read().await;

    let filtered: Vec<DiscoveredPeer> = discovered
        .iter()
        .filter(|d| !paired.iter().any(|p| p.peer_id == d.peer_id))
        .cloned()
        .collect();

    Ok(DiscoveryRefreshResult {
        discovered_peers: filtered,
        paired_count: summary.total_peers,
        connections_healthy: summary.success,
    })
}

/// Share clipboard content with paired peers.
/// Called internally by handle_shared_content for Android/iOS share intents.
async fn share_clipboard_content(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    content: String,
) -> Result<()> {
    use crate::clipboard::ClipboardEntry;
    use crate::network::{ClipboardMessage, NetworkCommand};
    use crate::security::{encrypt_content, hash_content};
    use chrono::Utc;
    use tauri::Emitter;

    // Limit clipboard content size to prevent memory exhaustion (1MB max)
    use crate::network::MAX_CLIPBOARD_CONTENT_BYTES as MAX_CLIPBOARD_SIZE;
    if content.len() > MAX_CLIPBOARD_SIZE {
        return Err(ClipperError::InvalidInput(
            "Clipboard content too large (max 1MB)".into(),
        ));
    }

    let content_hash = hash_content(&content);

    // Get device info
    let (device_id, device_name) = {
        let device_identity = state.device_identity.read().await;
        let identity = device_identity
            .as_ref()
            .ok_or(ClipperError::NotInitialized)?;
        (identity.device_id.clone(), identity.device_name.clone())
    };

    let broadcast_count = {
        // Check if we have any paired peers
        let paired_peers = state.paired_peers.read().await;
        if paired_peers.is_empty() {
            return Err(ClipperError::Pairing("No paired peers".into()));
        }

        // Encrypt and send to EACH paired peer with their specific shared secret
        let tx = state.network_command_tx.read().await;
        let mut broadcast_count = 0;

        for peer in paired_peers.iter() {
            let encrypted = encrypt_content(content.as_bytes(), &peer.shared_secret)
                .map_err(|e| ClipperError::Encryption(e.to_string()))?;

            let msg = ClipboardMessage {
                id: uuid::Uuid::new_v4().to_string(),
                content_hash: content_hash.clone(),
                encrypted_content: encrypted,
                timestamp: Utc::now(),
                origin_device_id: device_id.clone(),
                origin_device_name: device_name.clone(),
                content_type: None,
                file_name: None,
            };

            // Send via network
            if let Some(tx) = tx.as_ref() {
                tx.send(NetworkCommand::SendClipboard {
                    peer_id: peer.peer_id.clone(),
                    message: msg.clone(),
                })
                .await
                .map_err(|_| ClipperError::ChannelSend)?;
                state.store_buffered_message(&peer.peer_id, msg).await;
                broadcast_count += 1;
            }
        }

        broadcast_count
    };

    if broadcast_count == 0 {
        return Err(ClipperError::ChannelSend);
    }

    // Add to history (once, not per peer)
    let entry = ClipboardEntry::new_local(content, &device_id, &device_name);
    state.add_clipboard_entry(entry.clone()).await;

    // Emit to frontend
    let _ = app_handle.emit("clipboard-sent", entry);
    crate::tray::refresh_tray_global();
    crate::notify_online_peers_changed(&state).await;

    Ok(())
}

/// Photo folders on this phone (MediaStore relative paths), for picking the
/// screenshot folder. Empty on desktop, or before photo access is granted.
#[tauri::command]
pub async fn get_media_folders() -> Result<Vec<String>> {
    #[cfg(target_os = "android")]
    {
        Ok(crate::android_bridge::media_folders())
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(Vec::new())
    }
}

/// Currently online paired devices (ready to receive files).
#[tauri::command]
pub async fn get_online_peers(
    state: State<'_, AppState>,
) -> Result<Vec<crate::transfer::OnlinePeer>> {
    Ok(crate::transfer::online_paired_peers(&state).await)
}

/// Sends files from disk (dropped on the window) to paired devices.
/// Returns how many were sent; the first error is returned if none could be.
#[tauri::command]
pub async fn send_files(paths: Vec<String>, peer_ids: Option<Vec<String>>) -> Result<usize> {
    let mut sent = 0;
    let mut first_error = None;
    for path in paths {
        let path = std::path::PathBuf::from(path);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        let result = match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => Err(format!("{} is a folder; send files instead", name)),
            Ok(_) => {
                crate::transfer::send_path(path, None, None, false, peer_ids.clone()).await
            }
            Err(e) => Err(format!("Cannot read {}: {}", name, e)),
        };
        match result {
            Ok(_) => sent += 1,
            Err(e) => {
                warn!("{}", e);
                first_error.get_or_insert(e);
            }
        }
    }
    match (sent, first_error) {
        (0, Some(e)) => Err(ClipperError::Network(e)),
        _ => Ok(sent),
    }
}

/// Brings up the main window with the file recipient picker for `paths`.
#[tauri::command]
pub async fn open_file_recipient_picker(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    if state.device_identity.read().await.is_none() {
        return Err(ClipperError::Network(
            "Not ready yet: unlock the app first".into(),
        ));
    }
    let peers = crate::transfer::online_paired_peers(&state).await;
    if peers.is_empty() {
        return Err(ClipperError::Network(
            crate::transfer::ERR_NO_ONLINE_DEVICES.into(),
        ));
    }
    crate::emit_pick_file_recipients(&app_handle, paths, peers);
    Ok(())
}

/// Large incoming files waiting for the user's answer.
#[tauri::command]
pub async fn get_file_offers() -> Result<Vec<crate::transfer::PendingOffer>> {
    Ok(crate::transfer::pending_offers())
}

/// Accept or decline a large incoming file.
#[tauri::command]
pub async fn respond_file_offer(id: String, accept: bool) -> Result<bool> {
    Ok(crate::transfer::respond_offer(&id, accept))
}

/// Currently active or waiting file transfers.
#[tauri::command]
pub async fn get_active_transfers() -> Result<Vec<crate::transfer::TransferProgress>> {
    Ok(crate::transfer::active_transfers())
}

/// Cancel an active or waiting file transfer.
#[tauri::command]
pub async fn cancel_transfer(id: String) -> Result<bool> {
    Ok(crate::transfer::cancel_transfer(&id))
}

/// Returns the resolved folder path where received files are saved.
#[tauri::command]
pub async fn get_resolved_received_files_dir(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String> {
    let configured = state.settings.read().await.received_files_dir.clone();
    #[cfg(target_os = "android")]
    {
        let _ = app;
        Ok(crate::android_bridge::resolve_display_dir(&configured))
    }
    #[cfg(desktop)]
    {
        let resolved = crate::files::resolve_dir(&configured, || {
            use tauri::Manager;
            app.path().download_dir().ok()
        });
        Ok(resolved
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default())
    }
    #[cfg(not(any(desktop, target_os = "android")))]
    {
        let _ = app;
        Ok(configured)
    }
}

/// Opens the native folder picker for received files and returns the chosen path (desktop)
/// or persisted SAF tree URI (Android), or `None` if cancelled / unsupported.
#[tauri::command]
pub async fn pick_received_files_dir(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> std::result::Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let initial = {
            let s = state.settings.read().await;
            crate::files::resolve_dir(&s.received_files_dir, || {
                use tauri::Manager;
                app.path().download_dir().ok()
            })
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            use objc2::MainThreadMarker;
            use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
            use objc2_foundation::{NSString, NSURL};

            let result = MainThreadMarker::new().and_then(|mtm| {
                let panel = NSOpenPanel::openPanel(mtm);
                panel.setCanChooseDirectories(true);
                panel.setCanChooseFiles(false);
                panel.setCanCreateDirectories(true);
                panel.setAllowsMultipleSelection(false);
                if let Some(dir) = initial.as_ref().filter(|d| d.exists()) {
                    let path = NSString::from_str(&dir.to_string_lossy());
                    let url = NSURL::fileURLWithPath(&path);
                    panel.setDirectoryURL(Some(&url));
                }
                if panel.runModal() == NSModalResponseOK {
                    panel.URL().and_then(|u| u.path()).map(|p| p.to_string())
                } else {
                    None
                }
            });
            let _ = tx.send(result);
        })
        .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())
    }
    #[cfg(target_os = "windows")]
    {
        let initial = {
            let s = state.settings.read().await;
            crate::files::resolve_dir(&s.received_files_dir, || {
                use tauri::Manager;
                app.path().download_dir().ok()
            })
        };
        tokio::task::spawn_blocking(move || crate::windows_dialogs::pick_folder(initial.as_deref()))
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(target_os = "android")]
    {
        let _ = (app, state);
        crate::android_bridge::pick_folder().await
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "android")))]
    {
        let _ = (app, state);
        Ok(None)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessibilityStatus {
    pub applicable: bool,
    pub enabled: bool,
    pub sideloaded: bool,
}

#[tauri::command]
pub async fn get_accessibility_status() -> Result<AccessibilityStatus> {
    #[cfg(target_os = "android")]
    {
        if let Some((enabled, sideloaded)) = crate::android_bridge::accessibility_status() {
            Ok(AccessibilityStatus {
                applicable: true,
                enabled,
                sideloaded,
            })
        } else {
            Ok(AccessibilityStatus {
                applicable: false,
                enabled: true,
                sideloaded: false,
            })
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(AccessibilityStatus {
            applicable: false,
            enabled: true,
            sideloaded: false,
        })
    }
}

#[tauri::command]
pub async fn open_accessibility_settings() -> Result<()> {
    #[cfg(target_os = "android")]
    {
        crate::android_bridge::open_accessibility_settings();
    }
    Ok(())
}

#[tauri::command]
pub async fn open_app_info_settings() -> Result<()> {
    #[cfg(target_os = "android")]
    {
        crate::android_bridge::open_app_info();
    }
    Ok(())
}

#[tauri::command]
pub async fn check_for_update(
    app_handle: AppHandle,
) -> Result<Option<crate::updater::UpdateInfo>> {
    crate::updater::check_for_update(&app_handle)
        .await
        .map_err(ClipperError::Network)
}

#[tauri::command]
pub async fn install_update(
    app_handle: AppHandle,
) -> Result<crate::updater::InstallUpdateResult> {
    crate::updater::install_update(&app_handle)
        .await
        .map_err(ClipperError::Network)
}

/// Show the floating file drop zone window (optionally as a brief preview).
#[tauri::command]
pub async fn show_drop_window(app_handle: AppHandle, preview: Option<bool>) -> Result<()> {
    #[cfg(desktop)]
    {
        let is_preview = preview.unwrap_or(false);
        crate::drop_window::show_drop_window(&app_handle, is_preview, !is_preview).await;
    }
    #[cfg(not(desktop))]
    {
        let _ = (app_handle, preview);
    }
    Ok(())
}

/// Hide the floating file drop zone window.
#[tauri::command]
pub async fn hide_drop_window(app_handle: AppHandle) -> Result<()> {
    crate::drop_window::hide_drop_window(&app_handle);
    Ok(())
}

/// Mark the drop zone as busy so auto-hide does not dismiss it mid-send.
#[tauri::command]
pub async fn set_drop_window_busy(busy: bool) -> Result<()> {
    crate::drop_window::set_busy(busy);
    Ok(())
}

/// Open the native file picker and send the chosen files to paired peers.
#[tauri::command]
pub async fn pick_and_send_files(app_handle: AppHandle) -> Result<()> {
    #[cfg(desktop)]
    {
        crate::tray::open_send_file_dialog(&app_handle);
    }
    #[cfg(not(desktop))]
    {
        let _ = app_handle;
    }
    Ok(())
}

#[cfg(desktop)]
fn validate_received_file_path(path: &str) -> Result<()> {
    let p = std::path::Path::new(path);
    if !crate::drop_window::is_recent_received_path(p) {
        return Err(ClipperError::InvalidInput("Unknown received file".into()));
    }
    if !p.exists() {
        return Err(ClipperError::InvalidInput("File no longer exists".into()));
    }
    Ok(())
}

/// Open a recently received file with the system default handler.
#[tauri::command]
pub async fn open_received_file(app_handle: AppHandle, path: String) -> Result<()> {
    #[cfg(desktop)]
    {
        use tauri_plugin_opener::OpenerExt;
        validate_received_file_path(&path)?;
        app_handle
            .opener()
            .open_path(&path, None::<&str>)
            .map_err(|e| ClipperError::Storage(e.to_string()))?;
        Ok(())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app_handle, path);
        Err(ClipperError::NotSupported(
            "Opening received files is not supported on this platform".into(),
        ))
    }
}

/// Reveal a recently received file in the system file manager.
#[tauri::command]
pub async fn reveal_received_file(app_handle: AppHandle, path: String) -> Result<()> {
    #[cfg(desktop)]
    {
        use tauri_plugin_opener::OpenerExt;
        validate_received_file_path(&path)?;
        app_handle
            .opener()
            .reveal_item_in_dir(&path)
            .map_err(|e| ClipperError::Storage(e.to_string()))?;
        Ok(())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app_handle, path);
        Err(ClipperError::NotSupported(
            "Opening received files is not supported on this platform".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::content::{ImageData, MIME_PNG};
    use crate::clipboard::{ClipContent, ClipboardChange};
    use tokio::sync::mpsc;

    fn sample_image() -> ImageData {
        ImageData {
            mime: MIME_PNG.to_string(),
            bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4],
            width: 1,
            height: 1,
        }
    }

    #[tokio::test]
    async fn enqueue_copied_history_content_sends_local_text() {
        let state = AppState::new();
        let (tx, mut rx) = mpsc::channel::<ClipboardChange>(4);
        *state.clipboard_tx.write().await = Some(tx);

        let content = ClipContent::Text("hello from history".to_string());
        let expected_hash = content.hash();
        enqueue_copied_history_content(&state, content.clone()).await;

        let change = rx.try_recv().expect("expected text change to be enqueued");
        assert!(change.is_local);
        assert_eq!(change.content_hash, expected_hash);
        assert_eq!(change.content, content);
    }

    #[tokio::test]
    async fn enqueue_copied_history_content_sends_image_when_sync_images_enabled() {
        let state = AppState::new();
        let (tx, mut rx) = mpsc::channel::<ClipboardChange>(4);
        *state.clipboard_tx.write().await = Some(tx);
        state.settings.write().await.sync_images = true;

        let content = ClipContent::Image(sample_image());
        let expected_hash = content.hash();
        enqueue_copied_history_content(&state, content.clone()).await;

        let change = rx.try_recv().expect("expected image change to be enqueued");
        assert!(change.is_local);
        assert_eq!(change.content_hash, expected_hash);
        assert_eq!(change.content, content);
    }

    #[tokio::test]
    async fn enqueue_copied_history_content_skips_image_when_sync_images_disabled() {
        let state = AppState::new();
        let (tx, mut rx) = mpsc::channel::<ClipboardChange>(4);
        *state.clipboard_tx.write().await = Some(tx);
        state.settings.write().await.sync_images = false;

        let content = ClipContent::Image(sample_image());
        enqueue_copied_history_content(&state, content).await;

        assert!(rx.try_recv().is_err());
    }
}
