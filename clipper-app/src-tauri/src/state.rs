use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use tokio::sync::{mpsc, Notify, RwLock};
use tracing::{debug, warn};

use crate::clipboard::ClipboardEntry;
use crate::error::Result;
use crate::network::protocol::ClipboardMessage;
use crate::network::{DiscoveredPeer, NetworkCommand, NetworkStatus, PeerConnectionType};
use crate::security::PairingSession;
use crate::storage::{AppSettings, DeviceIdentity, PairedPeer};
use crate::vault::{VaultManager, VaultStatus};

/// Maximum number of messages to buffer per peer (and maximum items returned per sync).
pub const SYNC_MAX_BUFFER_SIZE: usize = 20;

/// Time-to-live for offline history sync in seconds (24 hours).
/// Messages older than this are filtered out during sync.
pub const SYNC_TTL_SECONDS: i64 = 60 * 60 * 24;

/// Maximum age in seconds for a synced item to overwrite the receiver's active OS clipboard.
/// Older synced items are still added to history without overwriting the clipboard.
pub const SYNC_CLIPBOARD_APPLY_TTL_SECONDS: i64 = 60 * 5;

/// Returns true iff a synced message should also update the active OS clipboard:
/// it must be within `SYNC_CLIPBOARD_APPLY_TTL_SECONDS` of `now` and strictly newer
/// than `latest_history_timestamp` (if any).
pub fn should_apply_synced_to_clipboard(
    msg_timestamp: DateTime<Utc>,
    now: DateTime<Utc>,
    latest_history_timestamp: Option<DateTime<Utc>>,
) -> bool {
    now.signed_duration_since(msg_timestamp) < Duration::seconds(SYNC_CLIPBOARD_APPLY_TTL_SECONDS)
        && latest_history_timestamp.is_none_or(|latest| msg_timestamp > latest)
}

/// Clipboard content received while app was in background (Android)
#[derive(Debug, Clone)]
pub struct PendingClipboard {
    pub content: String,
    pub from_device: String,
}

/// Shared by the window (Tauri) and the background core: every field is an
/// `Arc`, so clones are the same state. See `crate::core::state`.
#[derive(Clone)]
pub struct AppState {
    pub device_identity: Arc<RwLock<Option<DeviceIdentity>>>,
    pub settings: Arc<RwLock<AppSettings>>,
    pub paired_peers: Arc<RwLock<Vec<PairedPeer>>>,
    pub discovered_peers: Arc<RwLock<Vec<DiscoveredPeer>>>,
    pub clipboard_history: Arc<RwLock<Vec<ClipboardEntry>>>,
    pub network_status: Arc<RwLock<NetworkStatus>>,
    pub pairing_sessions: Arc<RwLock<Vec<PairingSession>>>,
    pub network_command_tx: Arc<RwLock<Option<mpsc::Sender<NetworkCommand>>>>,
    /// Clipboard content received while app was in background (mobile only)
    /// This is processed when app resumes to foreground
    pub pending_clipboard: Arc<RwLock<Option<PendingClipboard>>>,
    /// Whether the app is currently in foreground (tracked for mobile)
    pub is_foreground: Arc<RwLock<bool>>,
    /// Peers confirmed ready to receive broadcast messages.
    /// This is protocol-agnostic - the network layer determines what "ready" means.
    pub ready_peers: Arc<RwLock<HashSet<String>>>,
    /// Active transport path classification per connected peer (`lan` / `p2p` / `relay`).
    pub peer_connection_types: Arc<RwLock<HashMap<String, PeerConnectionType>>>,
    /// Local iroh EndpointId (string form) once network services have started.
    pub endpoint_id: Arc<RwLock<Option<String>>>,
    /// Current vault authentication status
    pub vault_status: Arc<RwLock<VaultStatus>>,
    /// VaultManager instance for encrypted storage (only present when vault is open)
    pub vault_manager: Arc<RwLock<Option<VaultManager>>>,
    /// Running clipboard monitor, kept so locking the vault can stop it.
    pub clipboard_monitor: Arc<RwLock<Option<Arc<crate::clipboard::ClipboardMonitor>>>>,
    /// Channel for pushing explicit local clipboard actions (e.g. re-copying from history)
    /// into the broadcast pipeline.
    pub clipboard_tx: Arc<RwLock<Option<mpsc::Sender<crate::clipboard::ClipboardChange>>>>,

    // =========================================================================
    // Connection Management State
    // =========================================================================
    /// Guard against concurrent reconnection attempts.
    /// Only one ensure_connected() operation runs at a time.
    pub reconnect_in_progress: Arc<AtomicBool>,

    /// Count of pending dial attempts during reconnection.
    /// Decremented as connections succeed or fail.
    pub pending_dials: Arc<AtomicUsize>,

    /// Notified when all pending dials complete.
    /// Used by ensure_connected() to await completion.
    pub dials_complete_notify: Arc<Notify>,

    /// Per-recipient buffering: we store messages WE sent that THEY missed.
    /// Key = peer_id of the recipient (who missed the message)
    /// Value = messages we sent that they should receive on reconnection
    ///
    /// ALWAYS buffer for all paired peers, regardless of online status.
    /// This handles the race condition where a peer goes offline mid-transmission.
    /// Message buffers for offline peers.
    /// Maps peer_id -> buffered messages (messages WE sent that THEY missed).
    pub message_buffers: Arc<RwLock<HashMap<String, Vec<ClipboardMessage>>>>,

    /// Recent images by content hash, newest last. History keeps only a description
    /// of an image (the vault stays small), so this lets "copy" work again for
    /// images seen while the app has been running.
    pub image_cache: Arc<RwLock<Vec<(String, crate::clipboard::ClipContent)>>>,
}

/// How many recent images stay in memory for re-copying from history.
const IMAGE_CACHE_SIZE: usize = 10;

impl AppState {
    async fn should_persist_images(&self) -> bool {
        let s = self.settings.read().await;
        s.keep_history && s.keep_history_images
    }

    async fn current_vault_key(&self) -> Option<crate::vault::VaultKey> {
        self.vault_manager
            .read()
            .await
            .as_ref()
            .and_then(|m| m.vault_key())
    }

    async fn warm_ram_image_cache(&self, hash: String, content: crate::clipboard::ClipContent) {
        let mut cache = self.image_cache.write().await;
        cache.retain(|(h, _)| !h.eq_ignore_ascii_case(&hash));
        cache.push((hash, content));
        if cache.len() > IMAGE_CACHE_SIZE {
            cache.remove(0);
        }
    }

    pub async fn remember_image(&self, content: &crate::clipboard::ClipContent) {
        let crate::clipboard::ClipContent::Image(img) = content else {
            return;
        };
        let hash = content.hash();
        self.warm_ram_image_cache(hash.clone(), content.clone())
            .await;

        if self.should_persist_images().await {
            if let Some(key) = self.current_vault_key().await {
                let bytes = img.bytes.clone();
                match tokio::task::spawn_blocking(move || {
                    crate::vault::image_store::save_image(&hash, &bytes, &key)
                })
                .await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => warn!("Failed to persist history image: {}", e),
                    Err(e) => warn!("Failed to join history image save task: {}", e),
                }
            }
        }
    }

    pub async fn cached_image(&self, hash: &str) -> Option<crate::clipboard::ClipContent> {
        {
            let cache = self.image_cache.read().await;
            if let Some((_, content)) = cache.iter().find(|(h, _)| h.eq_ignore_ascii_case(hash)) {
                return Some(content.clone());
            }
        }

        if !self.should_persist_images().await {
            return None;
        }
        let key = self.current_vault_key().await?;
        let hash_owned = hash.to_string();
        let loaded = tokio::task::spawn_blocking(move || {
            crate::vault::image_store::load_image(&hash_owned, &key)
        })
        .await;

        match loaded {
            Ok(Ok(Some(bytes))) => {
                let img = crate::clipboard::content::ImageData::from_encoded(bytes)?;
                let content = crate::clipboard::ClipContent::Image(img);
                self.warm_ram_image_cache(hash.to_string(), content.clone())
                    .await;
                Some(content)
            }
            Ok(Ok(None)) => None,
            Ok(Err(e)) => {
                warn!("Failed to load persisted history image: {}", e);
                None
            }
            Err(e) => {
                warn!("Failed to join history image load task: {}", e);
                None
            }
        }
    }

    pub async fn active_history_image_hashes(&self) -> HashSet<String> {
        let history = self.clipboard_history.read().await;
        history
            .iter()
            .filter(|e| e.content_type.is_some())
            .map(|e| e.content_hash.to_ascii_lowercase())
            .collect()
    }

    pub async fn reconcile_persisted_images(&self) {
        if self.should_persist_images().await {
            let hashes = self.active_history_image_hashes().await;
            match tokio::task::spawn_blocking(move || {
                crate::vault::image_store::prune_images(&hashes)
            })
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => warn!("Failed to prune persisted history images: {}", e),
                Err(e) => warn!("Failed to join history image prune task: {}", e),
            }
        } else {
            match tokio::task::spawn_blocking(crate::vault::image_store::clear_all_images).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => warn!("Failed to clear persisted history images: {}", e),
                Err(e) => warn!("Failed to join history image clear task: {}", e),
            }
        }
    }

    pub async fn persist_cached_history_images(&self) {
        if !self.should_persist_images().await {
            return;
        }
        let Some(key) = self.current_vault_key().await else {
            return;
        };
        let active_hashes = self.active_history_image_hashes().await;
        let to_save: Vec<(String, Vec<u8>)> = {
            let cache = self.image_cache.read().await;
            cache
                .iter()
                .filter_map(|(hash, content)| {
                    if !active_hashes.contains(&hash.to_ascii_lowercase()) {
                        return None;
                    }
                    match content {
                        crate::clipboard::ClipContent::Image(img) => {
                            Some((hash.clone(), img.bytes.clone()))
                        }
                        crate::clipboard::ClipContent::Text(_) => None,
                    }
                })
                .collect()
        };

        if to_save.is_empty() {
            return;
        }

        if let Err(e) = tokio::task::spawn_blocking(move || {
            for (hash, bytes) in to_save {
                if let Err(err) = crate::vault::image_store::save_image(&hash, &bytes, &key) {
                    warn!("Failed to persist cached history image {}: {}", hash, err);
                }
            }
        })
        .await
        {
            warn!("Failed to join persist cached images task: {}", e);
        }
    }

    pub async fn clear_images(&self) {
        self.image_cache.write().await.clear();
        match tokio::task::spawn_blocking(crate::vault::image_store::clear_all_images).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => warn!("Failed to clear persisted history images: {}", e),
            Err(e) => warn!("Failed to join history image clear task: {}", e),
        }
    }

    pub fn new() -> Self {
        Self {
            device_identity: Arc::new(RwLock::new(None)),
            settings: Arc::new(RwLock::new(AppSettings::default())),
            paired_peers: Arc::new(RwLock::new(Vec::new())),
            discovered_peers: Arc::new(RwLock::new(Vec::new())),
            clipboard_history: Arc::new(RwLock::new(Vec::new())),
            network_status: Arc::new(RwLock::new(NetworkStatus::Disconnected)),
            pairing_sessions: Arc::new(RwLock::new(Vec::new())),
            network_command_tx: Arc::new(RwLock::new(None)),
            pending_clipboard: Arc::new(RwLock::new(None)),
            is_foreground: Arc::new(RwLock::new(true)), // Assume foreground at start
            ready_peers: Arc::new(RwLock::new(HashSet::new())), // No peers ready initially
            peer_connection_types: Arc::new(RwLock::new(HashMap::new())),
            endpoint_id: Arc::new(RwLock::new(None)),
            vault_status: Arc::new(RwLock::new(VaultStatus::NotSetup)), // Vault starts as not setup
            vault_manager: Arc::new(RwLock::new(None)), // No vault manager until unlocked
            clipboard_monitor: Arc::new(RwLock::new(None)), // Set when services start
            clipboard_tx: Arc::new(RwLock::new(None)),

            // Connection management
            reconnect_in_progress: Arc::new(AtomicBool::new(false)),
            pending_dials: Arc::new(AtomicUsize::new(0)),
            dials_complete_notify: Arc::new(Notify::new()),

            // Sync message buffers (per-recipient)
            message_buffers: Arc::new(RwLock::new(HashMap::new())),
            image_cache: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub async fn add_clipboard_entry(&self, mut entry: ClipboardEntry) {
        let active_hashes: HashSet<String> = {
            let mut history = self.clipboard_history.write().await;

            // Check for existing entry with the same content hash (deduplication)
            if let Some(idx) = history
                .iter()
                .position(|e| e.content_hash == entry.content_hash)
            {
                // Remove existing entry - it will be reinserted at the correct position
                let existing = history.remove(idx);
                if entry.thumbnail.is_none() {
                    entry.thumbnail = existing.thumbnail;
                }
                debug!(
                    "Updated existing clipboard entry (will reinsert): {}",
                    &entry.content_hash[..8]
                );
            }

            // Insert at the correct chronological position by timestamp.
            // History is sorted newest-first, so find the first entry older than this one.
            // This is important for sync: synced messages may have older timestamps
            // and should appear in the correct position in history.
            let insert_pos = history
                .iter()
                .position(|e| e.timestamp < entry.timestamp)
                .unwrap_or(history.len());

            history.insert(insert_pos, entry);

            // Trim to max size from settings
            let max_size = self.settings.read().await.clipboard_history_limit;
            history.truncate(max_size);

            history
                .iter()
                .filter(|e| e.content_type.is_some())
                .map(|e| e.content_hash.to_ascii_lowercase())
                .collect()
        };

        // Flush-on-write: persist clipboard history immediately
        if let Err(e) = self.flush_clipboard_history().await {
            warn!("Failed to flush clipboard history: {}", e);
        }

        if self.should_persist_images().await {
            match tokio::task::spawn_blocking(move || {
                crate::vault::image_store::prune_images(&active_hashes)
            })
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => warn!("Failed to prune persisted history images: {}", e),
                Err(e) => warn!("Failed to join history image prune task: {}", e),
            }
        }
    }

    pub async fn is_peer_paired(&self, peer_id: &str) -> bool {
        let peers = self.paired_peers.read().await;
        peers.iter().any(|p| p.peer_id == peer_id)
    }

    /// Store a clipboard message in buffer for a specific peer.
    /// ALWAYS buffers, regardless of peer's online status (handles race conditions).
    /// Buffer is per-recipient: messages WE sent that THEY missed.
    pub async fn store_buffered_message(&self, peer_id: &str, message: ClipboardMessage) {
        let mut buffers = self.message_buffers.write().await;
        let buffer = buffers.entry(peer_id.to_string()).or_default();
        buffer.retain(|m| m.content_hash != message.content_hash);
        buffer.push(message);

        // Truncate to max size (keep the latest messages only)
        if buffer.len() > SYNC_MAX_BUFFER_SIZE {
            buffer.drain(0..buffer.len() - SYNC_MAX_BUFFER_SIZE);
        }

        debug!(
            "Buffered message for peer {} (buffer size: {})",
            peer_id,
            buffer.len()
        );
    }

    /// Get buffered messages for a specific peer (read-only, does NOT remove).
    /// Filters out expired messages (older than SYNC_TTL_SECONDS).
    /// Used when building HashListResponse for sync.
    pub async fn get_buffer_for_peer(&self, peer_id: &str) -> Vec<ClipboardMessage> {
        let buffers = self.message_buffers.read().await;
        let now = Utc::now();
        let ttl = Duration::seconds(SYNC_TTL_SECONDS);

        buffers
            .get(peer_id)
            .map(|msgs| {
                msgs.iter()
                    .filter(|msg| now.signed_duration_since(msg.timestamp) < ttl)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Find a message by content_hash in a SPECIFIC peer's buffer.
    /// Used when peer requests specific content via ContentRequest.
    /// Only searches the requesting peer's buffer to ensure correct encryption.
    pub async fn find_message_for_peer_by_hash(
        &self,
        peer_id: &str,
        hash: &str,
    ) -> Option<ClipboardMessage> {
        let buffers = self.message_buffers.read().await;
        buffers
            .get(peer_id)
            .and_then(|buffer| buffer.iter().find(|msg| msg.content_hash == hash).cloned())
    }

    /// Remove a specific message from a specific peer's buffer by content_hash.
    /// Called after peer successfully receives content via ContentResponse.
    pub async fn remove_buffered_message_for_peer(&self, peer_id: &str, hash: &str) {
        let mut buffers = self.message_buffers.write().await;
        if let Some(buffer) = buffers.get_mut(peer_id) {
            let before_len = buffer.len();
            buffer.retain(|msg| msg.content_hash != hash);
            if buffer.len() < before_len {
                debug!(
                    "Removed buffered message {} for peer {} (was delivered)",
                    &hash[..8.min(hash.len())],
                    peer_id
                );
            }
        }
    }

    /// Flush paired peers to vault immediately.
    ///
    /// This should be called after any mutation to paired_peers:
    /// - After pairing completes
    /// - After unpairing
    /// - After peer name updates
    pub async fn flush_paired_peers(&self) -> Result<()> {
        let mut vault_manager = self.vault_manager.write().await;
        if let Some(ref mut manager) = *vault_manager {
            let peers = self.paired_peers.read().await;
            manager.set_paired_peers(&peers)?;
            manager.flush()?;
            debug!("Flushed {} paired peers to vault", peers.len());
            Ok(())
        } else {
            warn!("Cannot flush paired peers: vault not open");
            Ok(()) // Don't error - vault might not be open yet
        }
    }

    /// Flush clipboard history to vault immediately.
    ///
    /// This should be called after any mutation to clipboard_history:
    /// - After adding a new entry
    /// - After clearing history
    ///
    /// Note: Only flushes if `keep_history` setting is enabled.
    pub async fn flush_clipboard_history(&self) -> Result<()> {
        let keep_history = self.settings.read().await.keep_history;
        if !keep_history {
            return Ok(()); // History persistence disabled
        }

        let mut vault_manager = self.vault_manager.write().await;
        if let Some(ref mut manager) = *vault_manager {
            let history = self.clipboard_history.read().await;
            manager.set_clipboard_history(&history)?;
            manager.flush()?;
            debug!("Flushed {} clipboard entries to vault", history.len());
            Ok(())
        } else {
            warn!("Cannot flush clipboard history: vault not open");
            Ok(())
        }
    }

    /// Flush device identity to vault immediately.
    ///
    /// This should be called after device identity changes:
    /// - After device name update in settings
    pub async fn flush_device_identity(&self) -> Result<()> {
        let mut vault_manager = self.vault_manager.write().await;
        if let Some(ref mut manager) = *vault_manager {
            let identity = self.device_identity.read().await;
            if let Some(ref id) = *identity {
                manager.set_device_identity(id)?;
                manager.flush()?;
                debug!("Flushed device identity to vault: {}", id.device_id);
            }
            Ok(())
        } else {
            warn!("Cannot flush device identity: vault not open");
            Ok(())
        }
    }

    /// Flush all vault data immediately.
    ///
    /// This is a convenience method that flushes all data types.
    /// Used primarily as a safety net in lifecycle handlers.
    pub async fn flush_all_to_vault(&self) -> Result<()> {
        let mut vault_manager = self.vault_manager.write().await;
        if let Some(ref mut manager) = *vault_manager {
            let keep_history = self.settings.read().await.keep_history;

            // Flush clipboard history if enabled
            if keep_history {
                let history = self.clipboard_history.read().await;
                if let Err(e) = manager.set_clipboard_history(&history) {
                    warn!("Failed to set clipboard history in vault: {}", e);
                }
            }

            // Always flush paired peers
            let peers = self.paired_peers.read().await;
            if let Err(e) = manager.set_paired_peers(&peers) {
                warn!("Failed to set paired peers in vault: {}", e);
            }

            // Flush to disk
            manager.flush()?;
            debug!("Flushed all data to vault");
            Ok(())
        } else {
            warn!("Cannot flush all to vault: vault not open");
            Ok(())
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_message(hash: &str, timestamp: DateTime<Utc>) -> ClipboardMessage {
        ClipboardMessage {
            id: format!("id-{hash}"),
            content_hash: hash.to_string(),
            encrypted_content: vec![1, 2, 3],
            timestamp,
            origin_device_id: "dev-1".to_string(),
            origin_device_name: "Device 1".to_string(),
            content_type: None,
            file_name: None,
        }
    }

    #[test]
    fn should_apply_synced_to_clipboard_checks_age_and_recency() {
        let now = Utc::now();
        let fresh = now - Duration::seconds(30);
        let newer_than_fresh = now - Duration::seconds(10);
        let older_than_fresh = now - Duration::seconds(60);
        let stale = now - Duration::seconds(SYNC_CLIPBOARD_APPLY_TTL_SECONDS + 1);

        // Fresh & no history -> true
        assert!(should_apply_synced_to_clipboard(fresh, now, None));
        // Fresh & newer than latest -> true
        assert!(should_apply_synced_to_clipboard(
            fresh,
            now,
            Some(older_than_fresh)
        ));
        // Fresh & older than latest -> false
        assert!(!should_apply_synced_to_clipboard(
            fresh,
            now,
            Some(newer_than_fresh)
        ));
        // Fresh & equal to latest -> false
        assert!(!should_apply_synced_to_clipboard(fresh, now, Some(fresh)));
        // Older than 5 min -> false
        assert!(!should_apply_synced_to_clipboard(stale, now, None));
        assert!(!should_apply_synced_to_clipboard(
            stale,
            now,
            Some(stale - Duration::seconds(10))
        ));
    }

    #[tokio::test]
    async fn store_buffered_message_deduplicates_and_keeps_latest_20() {
        let state = AppState::new();
        let base = Utc::now();

        for i in 0..25 {
            let msg = make_test_message(&format!("hash-{i:02}"), base + Duration::seconds(i));
            state.store_buffered_message("peer-1", msg).await;
        }

        // Re-pushing an existing hash deduplicates instead of duplicating
        let dup = make_test_message("hash-10", base + Duration::seconds(100));
        state.store_buffered_message("peer-1", dup).await;

        let buffered = state.get_buffer_for_peer("peer-1").await;
        assert_eq!(buffered.len(), SYNC_MAX_BUFFER_SIZE);
        assert_eq!(buffered.len(), 20);
        // Oldest 5 entries (hash-00..hash-04) were evicted
        for i in 0..5 {
            let evicted = format!("hash-{i:02}");
            assert!(buffered.iter().all(|m| m.content_hash != evicted));
        }
        // hash-10 appears exactly once at the newest slot
        assert_eq!(
            buffered.iter().filter(|m| m.content_hash == "hash-10").count(),
            1
        );
        assert_eq!(buffered.last().unwrap().content_hash, "hash-10");
        assert_eq!(
            buffered.last().unwrap().timestamp,
            base + Duration::seconds(100)
        );
    }
}
