#[cfg(target_os = "android")]
mod android_bridge;
mod clipboard;
mod commands;
mod drop_window;
mod error;
mod files;
mod network;
pub mod screen_lock;
mod security;
mod state;
mod storage;
mod sync_core;
mod transfer;
#[cfg(target_os = "android")]
mod headless;
mod tray;
mod updater;
pub mod vault;
#[cfg(target_os = "windows")]
mod windows_dialogs;

use chrono::Utc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use clipboard::{ClipContent, ClipboardChange, ClipboardEntry, ClipboardMonitor};
use network::{ClipboardMessage, NetworkCommand, NetworkEvent, NetworkManager};
use state::AppState;
#[cfg(any(target_os = "android", target_os = "ios"))]
use state::PendingClipboard;
use storage::{init_data_dir, load_settings};
use vault::{VaultManager, VaultStatus};

/// Track whether network services have been started (to prevent double-start)
static SERVICES_STARTED: AtomicBool = AtomicBool::new(false);

/// Sets up logging once per process: the window and the Android background core
/// may both start in the same process.
pub(crate) fn init_logging() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing_subscriber::registry()
            .with(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "clipper_app=debug,clipper_app_lib=debug,iroh=warn".into()),
            )
            .with(tracing_subscriber::fmt::layer())
            .try_init();
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logging();

    info!("Starting Clipper...");

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_clipper_share::init());

    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Opening the app again shows the window of the one already running.
            show_main_window(app);
        }))
        .plugin(tauri_plugin_updater::Builder::new().build());

    // Secure secret storage plugin (biometric on mobile, keyring on desktop)
    let builder = builder.plugin(tauri_plugin_clipper_secret::init());

    builder
        .manage(sync_core::state().clone())
        .setup(|app| {
            let app_handle = app.handle().clone();
            sync_core::set_app(app_handle.clone());

            // Setup system tray and window close interception (desktop only)
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                // macOS: Hide from Dock, show only in menu bar (system tray)
                #[cfg(target_os = "macos")]
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);

                if let Err(e) = tray::setup_tray(&app_handle) {
                    error!("Failed to setup system tray: {}", e);
                }

                drop_window::init_drop_window(&app_handle);
                drop_window::start_drag_monitor(app_handle.clone());

                // Intercept window close to hide to tray instead of quitting
                if let Some(window) = app.get_webview_window("main") {
                    let app_handle_for_window = app_handle.clone();
                    window.on_window_event(move |event| match event {
                        tauri::WindowEvent::CloseRequested { api, .. } => {
                            api.prevent_close();
                            mark_window_inactive();
                            if let Some(w) = app_handle_for_window.get_webview_window("main") {
                                let _ = w.hide();
                                let _ = app_handle_for_window.emit("app-minimized-to-tray", ());
                            }
                        }
                        tauri::WindowEvent::Focused(false) => {
                            mark_window_inactive();
                        }
                        tauri::WindowEvent::Focused(true) => {
                            if !lock_if_idle_expired(&app_handle_for_window) {
                                mark_window_active();
                            }
                        }
                        _ => {}
                    });
                }

                use tauri_plugin_autostart::MacosLauncher;
                // Started at login with --hidden: stay in the menu bar.
                app.handle().plugin(tauri_plugin_autostart::init(
                    MacosLauncher::LaunchAgent,
                    Some(vec![LAUNCHED_HIDDEN_ARG]),
                ))?;

                // Global shortcut plugin to toggle main window (bound from settings in initialize_app)
                use tauri_plugin_global_shortcut::{
                    Builder as GlobalShortcutBuilder, ShortcutState,
                };
                if let Err(e) = app.handle().plugin(
                    GlobalShortcutBuilder::new()
                        .with_handler(|app, _shortcut, event| {
                            if event.state == ShortcutState::Pressed {
                                if let Some(window) = app.get_webview_window("main") {
                                    if window.is_visible().unwrap_or(false)
                                        && window.is_focused().unwrap_or(false)
                                    {
                                        let _ = window.hide();
                                        mark_window_inactive();
                                    } else {
                                        show_main_window(app);
                                    }
                                }
                            }
                        })
                        .build(),
                ) {
                    warn!("Failed to initialize global shortcut plugin: {}", e);
                }
            }

            // Initialize app state
            tauri::async_runtime::spawn(async move {
                if let Err(e) = initialize_app(app_handle.clone()).await {
                    error!("Failed to initialize app: {}", e);
                }
                mark_initialized();
                #[cfg(desktop)]
                show_window_if_needed(&app_handle).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_network_status,
            commands::start_network,
            commands::stop_network,
            commands::reconnect_peers,
            commands::set_app_visibility,
            commands::process_pending_clipboard,
            commands::get_discovered_peers,
            commands::get_paired_peers,
            commands::remove_paired_peer,
            commands::initiate_pairing,
            commands::respond_to_pairing,
            commands::confirm_pairing,
            commands::cancel_pairing,
            commands::create_pairing_invite,
            commands::join_pairing_invite,
            commands::get_clipboard_history,
            commands::set_clipboard,
            commands::copy_history_entry,
            commands::get_history_image,
            commands::get_media_folders,
            commands::pick_received_files_dir,
            commands::get_online_peers,
            commands::send_files,
            commands::open_file_recipient_picker,
            commands::clear_clipboard_history,
            commands::get_settings,
            commands::update_settings,
            commands::get_device_info,
            commands::get_pairing_sessions,
            // Vault commands
            commands::get_vault_status,
            commands::check_secret_storage_availability,
            commands::get_vault_auth_method,
            commands::setup_vault_with_secure_storage,
            commands::setup_vault_with_pin,
            #[cfg(desktop)]
            commands::setup_vault_with_secure_storage_and_pin,
            commands::unlock_vault,
            commands::setup_vault_with_device_key,
            commands::get_file_offers,
            commands::respond_file_offer,
            commands::get_active_transfers,
            commands::cancel_transfer,
            commands::get_resolved_received_files_dir,
            commands::lock_vault,
            commands::get_screen_lock_info,
            commands::configure_screen_lock,
            commands::reset_vault,
            commands::flush_vault,
            // Share intent handling (Android)
            commands::handle_shared_content,
            // Connection management
            commands::refresh_connections,
            commands::refresh_discovery,
            // Android Accessibility Service status & deep-links
            commands::get_accessibility_status,
            commands::open_accessibility_settings,
            commands::open_app_info_settings,
            // In-app updates
            commands::check_for_update,
            commands::install_update,
            // Floating file drop zone window
            commands::show_drop_window,
            commands::hide_drop_window,
            commands::set_drop_window_busy,
            commands::pick_and_send_files,
            commands::open_received_file,
            commands::reveal_received_file,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // Handle app lifecycle events (especially for mobile)
            match event {
                tauri::RunEvent::Resumed => {
                    info!("App resumed from background (RunEvent::Resumed)");
                    let state = app_handle.state::<AppState>();
                    let app_handle_clone = app_handle.clone();

                    // Mark as foreground
                    let is_foreground = state.is_foreground.clone();
                    let tx_arc = state.network_command_tx.clone();
                    let pending_clipboard = state.pending_clipboard.clone();
                    let paired_peers_arc = state.paired_peers.clone();

                    tauri::async_runtime::spawn(async move {
                        info!("Resume async task started");

                        // Set foreground state
                        {
                            let mut fg = is_foreground.write().await;
                            *fg = true;
                            info!("Foreground state set to true");
                        }

                        // Get paired peers with their last-known addresses for reconnection fallback
                        let paired_peer_addresses: Vec<(String, Vec<String>)> = {
                            let peers = paired_peers_arc.read().await;
                            peers
                                .iter()
                                .filter(|p| !p.last_known_addresses.is_empty())
                                .map(|p| (p.peer_id.clone(), p.last_known_addresses.clone()))
                                .collect()
                        };

                        // Reconnect to peers (using both mDNS cache and paired peer addresses)
                        let tx = tx_arc.read().await;
                        if let Some(tx) = tx.as_ref() {
                            if let Err(e) = tx
                                .send(NetworkCommand::ReconnectPeers {
                                    paired_peer_addresses,
                                })
                                .await
                            {
                                error!("Failed to send reconnect command: {}", e);
                            }
                        }

                        // Process pending clipboard (mobile background sync)
                        #[cfg(any(target_os = "android", target_os = "ios"))]
                        {
                            info!("Checking for pending clipboard...");
                            let pending = {
                                let mut p = pending_clipboard.write().await;
                                let has_pending = p.is_some();
                                info!("Pending clipboard present: {}", has_pending);
                                p.take()
                            };
                            if let Some(pending) = pending {
                                info!(
                                    "Processing pending clipboard from {} ({} chars)",
                                    pending.from_device,
                                    pending.content.len()
                                );
                                if let Err(e) = clipboard::monitor::set_clipboard_content(&pending.content) {
                                    error!("Failed to set pending clipboard: {}", e);
                                } else {
                                    info!("Pending clipboard copied successfully");
                                    // Notify frontend
                                    let _ = app_handle_clone.emit(
                                        "clipboard-synced-from-background",
                                        serde_json::json!({
                                            "content": pending.content,
                                            "fromDevice": pending.from_device,
                                        }),
                                    );
                                }
                            } else {
                                info!("No pending clipboard to process");
                            }
                        }

                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        {
                            let _ = pending_clipboard; // Suppress unused warning
                            let _ = app_handle_clone;
                        }
                    });
                }

                // Mobile: Handle app going to background via window focus loss
                // This clears ready_peers (connections drop when backgrounded) and flushes vault
                #[cfg(any(target_os = "android", target_os = "ios"))]
                tauri::RunEvent::WindowEvent {
                    event: tauri::WindowEvent::Focused(false),
                    ..
                } => {
                    info!("App lost focus (going to background)");
                    let app_handle_clone = app_handle.clone();

                    tauri::async_runtime::spawn(async move {
                        let state = app_handle_clone.state::<AppState>();

                        // Mark as background
                        {
                            let mut fg = state.is_foreground.write().await;
                            *fg = false;
                        }

                        // Clear ready peers (connections will drop when backgrounded),
                        // unless the Android sync service keeps them alive.
                        #[cfg(target_os = "android")]
                        let keeps_connections = android_bridge::is_connected();
                        #[cfg(not(target_os = "android"))]
                        let keeps_connections = false;
                        if !keeps_connections {
                            {
                                let mut ready = state.ready_peers.write().await;
                                ready.clear();
                            }
                            state.peer_connection_types.write().await.clear();
                            debug!("Cleared ready peers on background");
                            notify_online_peers_changed(&state).await;
                        }

                        // Safety net flush - data should already be persisted via flush-on-write
                        if let Err(e) = state.flush_all_to_vault().await {
                            error!("Failed to flush vault on background: {}", e);
                        } else {
                            debug!("Vault flushed on background");
                        }
                    });
                }

                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => {
                    show_main_window(app_handle);
                }

                // Desktop & Mobile: Flush vault on app exit (safety net)
                // NOTE: With flush-on-write pattern, data should already be persisted.
                // This blocking flush ensures any missed mutations are saved before exit.
                // Works on: macOS, Windows, Linux, iOS, Android
                tauri::RunEvent::ExitRequested { .. } => {
                    info!("App exit requested - safety flush");
                    let app_handle_clone = app_handle.clone();

                    // Spawn blocking task to ensure flush completes before exit
                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Runtime::new().unwrap();
                        rt.block_on(async {
                            let state = app_handle_clone.state::<AppState>();
                            if let Err(e) = state.flush_all_to_vault().await {
                                error!("Failed to flush vault on exit: {}", e);
                            } else {
                                info!("Vault safety-flushed before exit");
                            }
                        });
                    })
                    .join()
                    .ok();
                }

                _ => {}
            }
        });
}

/// Initialize the app - check vault status and load settings.
/// Network/clipboard services are NOT started here - they start after vault unlock.
async fn initialize_app(
    app_handle: AppHandle,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Initialize data directory first (required for all storage operations)
    init_data_dir(&app_handle)?;
    transfer::cleanup_stale_cache();

    let state = sync_core::state();
    let _init = sync_core::init_lock().await;

    // Load settings (always available - not sensitive)
    #[allow(unused_mut)]
    let mut settings = load_settings().unwrap_or_default();
    #[cfg(desktop)]
    enable_autostart_once(&app_handle, &mut settings);
    {
        let mut s = state.settings.write().await;
        *s = settings.clone();
    }
    apply_window_theme(&app_handle, &settings.theme);
    let _ = apply_global_shortcut(&app_handle, &settings.global_shortcut);
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    tray::refresh_tray_global();

    // The background core (Android service) may already have unlocked and started
    // sync in this process before the window opened.
    let already_open = state
        .vault_manager
        .read()
        .await
        .as_ref()
        .is_some_and(|m| m.is_open());
    if already_open {
        let status = *state.vault_status.read().await;
        sync_core::emit("vault-status", status);
        info!("Window opened; the core was already running");
        return Ok(());
    }

    // Check vault status
    let vault_exists = VaultManager::exists().unwrap_or(false);

    // Unlock with the device key, so sync starts without a PIN.
    let device_method = vault::load_auth_method().ok().flatten() == Some(vault::AuthMethod::Device);
    if vault_exists && (settings.remember_unlock || device_method) {
        if let Some(manager) = crate::vault::device_key::open(&app_handle).await {
            commands::finish_unlock(&state, manager).await;
            if settings.screen_lock_mode != storage::ScreenLockMode::Off
                && !settings.remember_unlock
            {
                *state.vault_status.write().await = VaultStatus::Locked;
                sync_core::emit("vault-status", VaultStatus::Locked);
                tray::refresh_tray_global();
            }
            info!("Vault unlocked at launch with the device key; sync started");
            return Ok(());
        }
    }

    let vault_status = if vault_exists {
        VaultStatus::Locked
    } else {
        VaultStatus::NotSetup
    };

    // Update state and emit event
    {
        let mut status = state.vault_status.write().await;
        *status = vault_status;
    }
    let _ = app_handle.emit("vault-status", &vault_status);

    info!(
        "Vault status: {:?} - waiting for authentication before starting services",
        vault_status
    );

    info!("Clipper initialized - vault authentication required");
    Ok(())
}

/// Clears `SERVICES_STARTED` if `start_network_services` bails out before finishing, so a
/// failed start does not leave the app permanently unable to bring networking up again.
struct ServicesStartGuard {
    armed: bool,
}

impl Drop for ServicesStartGuard {
    fn drop(&mut self) {
        if self.armed {
            SERVICES_STARTED.store(false, Ordering::SeqCst);
        }
    }
}

/// Shrinks an outgoing image per the compression setting (off the async runtime:
/// decoding a Retina screenshot takes tens of milliseconds). Other content passes through.
async fn compress_outgoing(
    change: ClipboardChange,
    level: clipboard::compress::ImageCompression,
) -> ClipboardChange {
    let ClipboardChange {
        content,
        content_hash,
        is_local,
    } = change;
    let ClipContent::Image(img) = content else {
        return ClipboardChange {
            content,
            content_hash,
            is_local,
        };
    };
    let started = std::time::Instant::now();
    let (img, smaller) = tokio::task::spawn_blocking(move || {
        // A decoder panic on a malformed image must not take the sync loop down.
        let smaller = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            clipboard::compress::compress(&img, level)
        }))
        .ok()
        .flatten();
        (img, smaller)
    })
    .await
    .expect("image compression task panicked");
    match smaller {
        Some(small) => {
            info!(
                "Image compressed: {}x{} {} KB -> {}x{} {} {} KB in {} ms",
                img.width,
                img.height,
                img.bytes.len() / 1024,
                small.width,
                small.height,
                small.mime,
                small.bytes.len() / 1024,
                started.elapsed().as_millis()
            );
            let content = ClipContent::Image(small);
            ClipboardChange {
                content_hash: content.hash(),
                content,
                is_local,
            }
        }
        None => ClipboardChange {
            content: ClipContent::Image(img),
            content_hash,
            is_local,
        },
    }
}

/// Saves a file a peer sent (shared file, new phone screenshot) into the
/// received-files folder and tells the UI. Android hands it to the sync service,
/// which puts it in Downloads.
async fn save_received_file(
    state: &AppState,
    name: &str,
    mime: Option<&str>,
    bytes: &[u8],
    from_device: &str,
) {
    let (accept, configured) = {
        let s = state.settings.read().await;
        (s.accept_files, s.received_files_dir.clone())
    };
    if !accept {
        info!("Ignoring file {} from {}: receiving files is off", name, from_device);
        return;
    }
    #[cfg(desktop)]
    {
        let _ = mime;
        let dir = match files::resolve_dir(&configured, || sync_core::app().and_then(|a| a.path().download_dir().ok())) {
            Some(dir) => dir,
            None => {
                error!("No folder to save received files to");
                return;
            }
        };
        let byte_len = bytes.len() as u64;
        let bytes = bytes.to_vec();
        let name_owned = name.to_string();
        let saved =
            tokio::task::spawn_blocking(move || files::save_unique(&dir, &name_owned, &bytes)).await;
        match saved {
            Ok(Ok(path)) => {
                info!("Saved {} from {} to {:?}", name, from_device, path);
                let file_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| name.to_string());
                sync_core::emit(
                    "file-received",
                    serde_json::json!({
                        "name": file_name,
                        "path": path.to_string_lossy(),
                        "from": from_device,
                    }),
                );
                if let Some(app) = sync_core::app() {
                    drop_window::show_received_file(
                        app,
                        file_name,
                        path.to_string_lossy().into_owned(),
                        from_device.to_string(),
                        byte_len,
                    );
                }
            }
            Ok(Err(e)) => error!("Could not save {} from {}: {}", name, from_device, e),
            Err(e) => error!("File save task failed: {}", e),
        }
    }
    #[cfg(target_os = "android")]
    {
        let mime = mime
            .map(str::to_string)
            .unwrap_or_else(|| files::guess_mime(name).to_string());
        if android_bridge::save_file(name, &mime, &configured, from_device, bytes) {
            info!("File {} from {} passed to Android for saving", name, from_device);
            sync_core::emit(
                "file-received",
                serde_json::json!({ "name": name, "path": "", "from": from_device }),
            );
        } else {
            warn!("Could not save file {} from {}: sync service not connected", name, from_device);
        }
    }
    #[cfg(target_os = "ios")]
    {
        let _ = (mime, bytes, configured);
        info!("Ignoring file {} from {}: not supported on iOS", name, from_device);
    }
}

/// Puts content received from a peer on this device's clipboard (or clears it).
///
/// Android: written by the native sync service when connected, which works even
/// while the UI is in the background. Otherwise mobile queues text until resume.
async fn apply_received_content(
    state: &AppState,
    monitor: &ClipboardMonitor,
    content: &ClipContent,
    from_device: &str,
) {
    // Prevent echo: register the hash *before* writing, or a poll landing between
    // the two reads it back as a local change and re-broadcasts it to the sender.
    let hash = if content.is_clear() {
        clipboard::monitor::CLEARED_HASH.to_string()
    } else {
        content.hash()
    };
    monitor.set_last_hash(hash).await;

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        *state.pending_clipboard.write().await = None;
    }

    #[cfg(target_os = "android")]
    if android_bridge::is_connected() {
        let written = match content {
            ClipContent::Text(t) if t.is_empty() => android_bridge::clear_clipboard(),
            ClipContent::Text(t) => android_bridge::write_clipboard(t),
            ClipContent::Image(img) => android_bridge::write_image(img),
        };
        if written {
            debug!("Clipboard written by Android sync service");
            return;
        }
    }

    if content.is_clear() {
        if let Err(e) = clipboard::monitor::clear_clipboard_content() {
            error!("Failed to clear clipboard: {}", e);
        }
        return;
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    let is_foreground = *state.is_foreground.read().await;
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let is_foreground = true;

    if is_foreground {
        if let Err(e) = clipboard::monitor::set_clipboard(content) {
            error!("Failed to set clipboard: {}", e);
        }
    } else {
        // Mobile background without the sync service: queue text until resume.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if let ClipContent::Text(text) = content {
            info!("App in background, queuing clipboard from {} (silent)", from_device);
            *state.pending_clipboard.write().await = Some(PendingClipboard {
                content: text.clone(),
                from_device: from_device.to_string(),
            });
        }
    }
    let _ = (state, from_device);
}

/// Mark network services as stopped so a later setup starts them again.
/// Called by `reset_vault` after it has torn the services down.
/// Paired peers with their last-known addresses, used to dial them when mDNS has not
/// (re)discovered them.
pub(crate) async fn paired_peer_addresses(state: &AppState) -> Vec<(String, Vec<String>)> {
    state
        .paired_peers
        .read()
        .await
        .iter()
        .map(|p| (p.peer_id.clone(), p.last_known_addresses.clone()))
        .collect()
}

/// Every 20 s, redial paired devices that are not connected. mDNS alone can miss a peer
/// for minutes (multicast dropped, interface came up late); this keeps sync self-healing.
/// Ends when the network manager is shut down (the channel closes).
fn spawn_paired_redial(tx: mpsc::Sender<NetworkCommand>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(20));
        tick.tick().await;
        loop {
            tick.tick().await;
            if tx.is_closed() {
                return;
            }
            let state = sync_core::state();
            let ready = state.ready_peers.read().await.clone();
            let missing: Vec<_> = paired_peer_addresses(state)
                .await
                .into_iter()
                .filter(|(id, _)| !ready.contains(id))
                .collect();
            if missing.is_empty() {
                continue;
            }
            debug!("Redialing {} paired peer(s) that are not connected", missing.len());
            if tx
                .send(NetworkCommand::ReconnectPeers {
                    paired_peer_addresses: missing,
                })
                .await
                .is_err()
            {
                return;
            }
        }
    });
}

/// Called when the OS reports a network change: rebuild the swarm and redial paired peers.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) async fn refresh_network() {
    let state = sync_core::state();
    let Some(tx) = state.network_command_tx.read().await.clone() else {
        return;
    };
    let _ = tx.send(NetworkCommand::RefreshNetwork).await;
}

pub fn mark_services_stopped() {
    SERVICES_STARTED.store(false, Ordering::SeqCst);
}

/// Emits `online-peers-changed` to the frontend, pushes updated online paired peers to the Android bridge, and refreshes the desktop drop zone.
pub(crate) async fn notify_online_peers_changed(state: &AppState) {
    let online = transfer::online_paired_peers(state).await;
    sync_core::emit("online-peers-changed", online);
    #[cfg(target_os = "android")]
    android_bridge::send_online_peers_from_state(state).await;
    #[cfg(desktop)]
    if let Some(app_handle) = sync_core::app() {
        drop_window::notify_state_changed(app_handle);
    }
}

/// Hides the drop zone, shows the main window, and opens the file recipient picker UI.
pub(crate) fn emit_pick_file_recipients<R: tauri::Runtime>(
    app_handle: &AppHandle<R>,
    paths: Vec<String>,
    peers: Vec<transfer::OnlinePeer>,
) {
    #[cfg(desktop)]
    {
        drop_window::hide_drop_window(app_handle);
        show_main_window(app_handle);
    }
    let _ = app_handle.emit(
        "pick-file-recipients",
        serde_json::json!({
            "paths": paths,
            "peers": peers,
        }),
    );
}

/// Returns true when auto-lock is configured and the elapsed inactive time meets or exceeds it.
pub fn is_idle_expired(elapsed: std::time::Duration, auto_lock_minutes: u32) -> bool {
    auto_lock_minutes > 0
        && elapsed >= std::time::Duration::from_secs(u64::from(auto_lock_minutes) * 60)
}

#[cfg(desktop)]
static LAST_WINDOW_INACTIVE_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

/// Records when the desktop window first became inactive so repeated blur/hide events keep the earliest timestamp.
#[cfg(desktop)]
pub fn mark_window_inactive() {
    let mut guard = LAST_WINDOW_INACTIVE_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(std::time::Instant::now());
    }
}

#[cfg(not(desktop))]
pub fn mark_window_inactive() {}

/// Clears the desktop window inactivity timestamp when the window is active or freshly unlocked.
#[cfg(desktop)]
pub fn mark_window_active() {
    let mut guard = LAST_WINDOW_INACTIVE_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

#[cfg(not(desktop))]
pub fn mark_window_active() {}

/// Locks the unlocked desktop window if wall-clock idle time exceeded `auto_lock_minutes`.
#[cfg(desktop)]
pub fn lock_if_idle_expired<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    let inactive_at = {
        let guard = LAST_WINDOW_INACTIVE_AT
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard
    };
    let Some(inactive_at) = inactive_at else {
        return false;
    };
    let elapsed = inactive_at.elapsed();

    let state = app.state::<AppState>();
    let Ok(settings) = state.settings.try_read() else {
        return false;
    };
    let auto_lock_minutes = settings.auto_lock_minutes;
    let screen_lock_mode = settings.screen_lock_mode;
    drop(settings);

    if !is_idle_expired(elapsed, auto_lock_minutes) {
        return false;
    }

    let window_lock_enabled = screen_lock_mode != storage::ScreenLockMode::Off
        || vault::load_auth_method().ok().flatten() != Some(vault::AuthMethod::Device);
    if !window_lock_enabled {
        return false;
    }

    let Ok(mut vault_status) = state.vault_status.try_write() else {
        return false;
    };
    if *vault_status != VaultStatus::Unlocked {
        return false;
    }

    *vault_status = VaultStatus::Locked;
    drop(vault_status);

    mark_window_active();
    let _ = app.emit("vault-status", VaultStatus::Locked);
    drop_window::hide_drop_window(app);
    tray::refresh_tray_global();
    info!("Window auto-locked after idle period");
    true
}

#[cfg(not(desktop))]
pub fn lock_if_idle_expired<R: tauri::Runtime>(_app: &tauri::AppHandle<R>) -> bool {
    false
}

/// Argument the login item starts the app with, so it stays in the menu bar.
#[cfg(desktop)]
const LAUNCHED_HIDDEN_ARG: &str = "--hidden";

/// The window starts hidden (macOS). Show it when the user opened the app
/// themselves, or when it needs them: first setup, or a PIN to unlock.
#[cfg(desktop)]
async fn show_window_if_needed(app: &AppHandle) {
    let hidden_launch = std::env::args().any(|a| a == LAUNCHED_HIDDEN_ARG);
    let unlocked = *app.state::<AppState>().vault_status.read().await == VaultStatus::Unlocked;
    if !hidden_launch || !unlocked {
        show_main_window(app);
    } else {
        mark_window_inactive();
        info!("Started at login: running in the menu bar");
    }
}

/// Shows and focuses the main window.
#[cfg(desktop)]
pub fn show_main_window<R: tauri::Runtime>(app: &AppHandle<R>) {
    lock_if_idle_expired(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Registers (or clears when empty) the global toggle shortcut from settings.
pub fn apply_global_shortcut(
    app: &tauri::AppHandle,
    shortcut: &str,
) -> std::result::Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = app.global_shortcut().unregister_all();
        let trimmed = shortcut.trim();
        if !trimmed.is_empty() {
            app.global_shortcut()
                .register(trimmed)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, shortcut);
        Ok(())
    }
}

/// Applies the user's theme preference ("system", "light", "dark") to the main desktop window.
pub fn apply_window_theme(app: &tauri::AppHandle, theme: &str) {
    #[cfg(desktop)]
    {
        use tauri::Manager;
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_theme(match theme {
                "light" => Some(tauri::Theme::Light),
                "dark" => Some(tauri::Theme::Dark),
                _ => None,
            });
        }
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, theme);
    }
}

/// Turns on start at login once, on the first launch of a release build. After
/// that the user's choice in Settings stands.
#[cfg(desktop)]
fn enable_autostart_once(app: &AppHandle, settings: &mut storage::AppSettings) {
    if settings.autostart_initialized || cfg!(debug_assertions) {
        return;
    }
    use tauri_plugin_autostart::ManagerExt;
    match app.autolaunch().enable() {
        Ok(()) => info!("Start at login turned on"),
        Err(e) => warn!("Could not turn on start at login: {}", e),
    }
    settings.autostart_initialized = true;
    if let Err(e) = storage::save_settings(settings) {
        warn!("Failed to save settings: {}", e);
    }
}

/// Set once launch has finished deciding the vault status (including the unlock
/// with the device key), so the window does not show the PIN screen meanwhile.
static INITIALIZED: AtomicBool = AtomicBool::new(false);
static INITIALIZED_NOTIFY: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

pub(crate) fn mark_initialized() {
    INITIALIZED.store(true, Ordering::SeqCst);
    INITIALIZED_NOTIFY.notify_waiters();
}

/// Waits (at most a few seconds) until launch has set the vault status.
pub async fn wait_until_initialized() {
    let notified = INITIALIZED_NOTIFY.notified();
    if INITIALIZED.load(Ordering::SeqCst) {
        return;
    }
    let _ = tokio::time::timeout(std::time::Duration::from_secs(8), notified).await;
}

/// Start network and clipboard services after vault is unlocked.
/// This is called from unlock_vault/setup_vault commands.
pub async fn start_network_services() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Prevent double-start
    if SERVICES_STARTED.swap(true, Ordering::SeqCst) {
        warn!("Network services already started, skipping");
        return Ok(());
    }

    // If anything below fails we must clear the flag, or the app can never start
    // networking again for the rest of the process lifetime.
    let mut start_guard = ServicesStartGuard { armed: true };

    let state = sync_core::state();

    // Get device identity from state (loaded from vault during unlock)
    let identity = {
        let id = state.device_identity.read().await;
        id.clone().ok_or("Device identity not loaded")?
    };
    info!(
        "Starting network services for device: {}",
        identity.device_id
    );

    // Get settings for clipboard poll interval
    let settings = state.settings.read().await.clone();

    // Get iroh secret key from vault manager (migrating if missing)
    let iroh_secret_key = {
        let mut manager = state.vault_manager.write().await;
        let m = manager.as_mut().ok_or("Vault not unlocked")?;
        match m.get_iroh_secret_key()? {
            Some(bytes) => bytes,
            None => {
                let bytes = iroh::SecretKey::generate().to_bytes();
                m.set_iroh_secret_key(bytes)?;
                m.flush()?;
                bytes
            }
        }
    };
    let local_endpoint_id = iroh::SecretKey::from_bytes(&iroh_secret_key)
        .public()
        .to_string();
    *state.endpoint_id.write().await = Some(local_endpoint_id.clone());
    info!("Loaded iroh secret key (endpoint ID: {})", local_endpoint_id);

    // Seed trusted peers set from persisted paired peers
    let initial_trusted_peers: std::collections::HashSet<iroh::EndpointId> = {
        let peers = state.paired_peers.read().await;
        peers
            .iter()
            .filter_map(|p| std::str::FromStr::from_str(&p.peer_id).ok())
            .collect()
    };

    // Create channels
    let (network_cmd_tx, network_cmd_rx) = mpsc::channel::<NetworkCommand>(100);
    let (network_event_tx, mut network_event_rx) = mpsc::channel::<NetworkEvent>(100);
    let (clipboard_tx, mut clipboard_rx) = mpsc::channel::<ClipboardChange>(100);

    // Store network command sender
    {
        let mut tx = state.network_command_tx.write().await;
        *tx = Some(network_cmd_tx.clone());
    }
    {
        let mut tx = state.clipboard_tx.write().await;
        *tx = Some(clipboard_tx.clone());
    }

    spawn_paired_redial(network_cmd_tx.clone());

    // Get device name and lan_only mode for network identification
    let device_name = identity.device_name.clone();
    let lan_only = settings.lan_only;

    // Start network manager
    let network_event_tx_clone = network_event_tx.clone();
    tokio::spawn(async move {
        match NetworkManager::new(
            network_cmd_rx,
            network_event_tx_clone,
            iroh_secret_key,
            device_name,
            lan_only,
            initial_trusted_peers,
        )
        .await
        {
            Ok(mut manager) => {
                info!(
                    "Network manager started, endpoint ID: {}",
                    manager.local_peer_id()
                );
                manager.run().await;
            }
            Err(e) => {
                error!("Failed to create network manager: {}", e);
            }
        }
    });

    // Start clipboard monitor (shared via Arc for echo prevention)
    let clipboard_monitor =
        std::sync::Arc::new(ClipboardMonitor::new(settings.clipboard_poll_interval_ms));
    clipboard_monitor
        .start(state.settings.clone(), clipboard_tx.clone())
        .await;
    #[cfg(target_os = "android")]
    android_bridge::start(
        clipboard_tx.clone(),
        clipboard_monitor.clone(),
        state.settings.clone(),
    )
    .await;
    let clipboard_monitor_network = clipboard_monitor.clone();

    // Keep a handle so locking the vault can stop the monitor
    {
        let mut stored = state.clipboard_monitor.write().await;
        *stored = Some(clipboard_monitor.clone());
    }

    // Handle clipboard changes - broadcast to network
        let network_cmd_tx_clipboard = network_cmd_tx.clone();
    tokio::spawn(async move {
        let state = sync_core::state();

        while let Some(change) = clipboard_rx.recv().await {
            // Check if auto-sync is enabled before broadcasting
            let auto_sync_enabled = state.settings.read().await.auto_sync_enabled;
            if !auto_sync_enabled {
                continue; // Skip broadcast when sync is paused
            }

            let change = if change.is_local && !state.paired_peers.read().await.is_empty() {
                let level = state.settings.read().await.image_compression;
                compress_outgoing(change, level).await
            } else {
                change
            };

            // The monitor already filters by hash change, and is_local ensures
            // we only broadcast user actions (not received clipboard updates)
            if change.is_local {
                // Get device info
                let device_identity = state.device_identity.read().await;
                if let Some(ref identity) = *device_identity {
                    // Check if we have any paired peers
                    let paired_peers = state.paired_peers.read().await;
                    if paired_peers.is_empty() {
                        continue;
                    }

                    // Encrypt and broadcast to EACH paired peer with their specific shared secret
                    // ALSO buffer for each peer - this handles the case where a peer goes offline
                    // mid-transmission (race condition). Sync will deliver the message later.
                    let mut broadcast_count = 0;
                    for peer in paired_peers.iter() {
                        match security::encrypt_content(
                            &change.content.wire_bytes(),
                            &peer.shared_secret,
                        ) {
                            Ok(encrypted) => {
                                let msg = ClipboardMessage {
                                    id: uuid::Uuid::new_v4().to_string(),
                                    content_hash: change.content_hash.clone(),
                                    encrypted_content: encrypted,
                                    timestamp: Utc::now(),
                                    origin_device_id: identity.device_id.clone(),
                                    origin_device_name: identity.device_name.clone(),
                                    content_type: change.content.wire_content_type(),
                                    file_name: None,
                                };

                                // 1. Send directly to this peer (wakes dial if disconnected)
                                if let Err(e) = network_cmd_tx_clipboard
                                    .send(NetworkCommand::SendClipboard {
                                        peer_id: peer.peer_id.clone(),
                                        message: msg.clone(),
                                    })
                                    .await
                                {
                                    error!("Failed to send clipboard to network: {}", e);
                                } else {
                                    broadcast_count += 1;
                                }

                                // 2. ALWAYS buffer for this peer (even if they appear online).
                                // This handles the race condition where peer goes offline
                                // mid-transmission. Sync ensures eventual delivery.
                                // A clear is not buffered: delivered late, it would wipe
                                // whatever the peer copied in the meantime.
                                if !change.is_clear() {
                                    state.store_buffered_message(&peer.peer_id, msg).await;
                                }
                            }
                            Err(e) => {
                                error!(
                                    "Failed to encrypt clipboard for peer {}: {}",
                                    peer.peer_id, e
                                );
                            }
                        }
                    }

                    if broadcast_count > 0 && !change.is_clear() {
                        // Add to history (once, not per peer)
                        state.remember_image(&change.content).await;
                        let entry = ClipboardEntry::for_content(
                            &change.content,
                            Utc::now(),
                            &identity.device_id,
                            &identity.device_name,
                            true,
                        );
                        state.add_clipboard_entry(entry.clone()).await;

                        // Emit to frontend
                        let _ = sync_core::emit("clipboard-sent", entry);
                        tray::refresh_tray_global();
                    }
                }
            }
        }
    });

    // Handle network events
        let network_cmd_tx_events = network_cmd_tx.clone();
    tokio::spawn(async move {
        let state = sync_core::state();
        // Clipboard monitor for echo prevention (set_last_hash after receiving)
        let clipboard_monitor = clipboard_monitor_network;
        // Network command sender for sync operations
        let network_cmd_tx = network_cmd_tx_events;

        while let Some(event) = network_event_rx.recv().await {
            match event {
                NetworkEvent::StatusChanged(status) => {
                    let mut s = state.network_status.write().await;
                    *s = status.clone();
                    let _ = sync_core::emit("network-status", status);
                }

                NetworkEvent::PeerDiscovered(peer) => {
                    // Check if this peer is already paired
                    let is_paired = {
                        let paired = state.paired_peers.read().await;
                        paired.iter().any(|p| p.peer_id == peer.peer_id)
                    };

                    // Update paired peer's last-known addresses for reconnection fallback
                    // This ensures we can reconnect even if mDNS expires later
                    if is_paired && !peer.addresses.is_empty() {
                        let mut should_flush = false;
                        {
                            let mut paired = state.paired_peers.write().await;
                            if let Some(paired_peer) =
                                paired.iter_mut().find(|p| p.peer_id == peer.peer_id)
                            {
                                // Update addresses if they've changed
                                if paired_peer.last_known_addresses != peer.addresses {
                                    debug!(
                                        "Updating last-known addresses for paired peer {}: {:?}",
                                        peer.peer_id, peer.addresses
                                    );
                                    paired_peer.last_known_addresses = peer.addresses.clone();
                                    paired_peer.last_seen = Some(Utc::now());
                                    should_flush = true;
                                }
                            }
                        }
                        // Flush to persist the updated addresses
                        if should_flush {
                            if let Err(e) = state.flush_paired_peers().await {
                                warn!("Failed to flush paired peers after address update: {}", e);
                            }
                        }
                    }

                    // Only add to discovered_peers if not already paired
                    if !is_paired {
                        let mut peers = state.discovered_peers.write().await;
                        // Update existing peer or add new one
                        if let Some(existing) = peers.iter_mut().find(|p| p.peer_id == peer.peer_id)
                        {
                            // Update with new info (e.g., device name from identify)
                            *existing = peer.clone();
                        } else {
                            peers.push(peer.clone());
                        }
                        let _ = sync_core::emit("peer-discovered", peer);
                    }
                }

                NetworkEvent::PeerLost(peer_id) => {
                    let mut peers = state.discovered_peers.write().await;
                    peers.retain(|p| p.peer_id != peer_id);
                    let _ = sync_core::emit("peer-lost", peer_id);
                }

                NetworkEvent::PeerNameUpdated {
                    peer_id,
                    device_name,
                } => {
                    // Update discovered peers
                    {
                        let mut peers = state.discovered_peers.write().await;
                        if let Some(peer) = peers.iter_mut().find(|p| p.peer_id == peer_id) {
                            peer.device_name = Some(device_name.clone());
                        }
                    }

                    // Update paired peers (release lock before flushing to avoid deadlock)
                    let updated_paired = {
                        let mut peers = state.paired_peers.write().await;
                        if let Some(peer) = peers.iter_mut().find(|p| p.peer_id == peer_id) {
                            if peer.device_name != device_name {
                                peer.device_name = device_name.clone();
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    };

                    // Flush-on-write: persist paired peers immediately
                    if updated_paired {
                        if let Err(e) = state.flush_paired_peers().await {
                            warn!("Failed to flush paired peers after name update: {}", e);
                        }
                    }

                    // Emit event for frontend to update
                    let _ = sync_core::emit(
                        "peer-name-updated",
                        serde_json::json!({
                            "peerId": peer_id,
                            "deviceName": device_name,
                        }),
                    );

                    if updated_paired {
                        info!("Updated paired peer {} name to '{}'", peer_id, device_name);
                        tray::refresh_tray_global();
                        notify_online_peers_changed(state).await;
                    }
                }

                NetworkEvent::PeerConnected(peer) => {
                    let _ = sync_core::emit("peer-connected", &peer);
                    tray::refresh_tray_global();

                    // Note: We don't mark as Connected here - wait for PeerReady
                    // which indicates gossipsub subscription is complete
                    debug!(
                        "Peer {} connected (awaiting gossipsub subscribe)",
                        peer.peer_id
                    );
                }

                NetworkEvent::PeerDisconnected(ref peer_id) => {
                    // Remove from ready_peers and path types
                    {
                        let mut ready = state.ready_peers.write().await;
                        ready.remove(peer_id);
                    }
                    state.peer_connection_types.write().await.remove(peer_id);

                    let _ = sync_core::emit("peer-disconnected", peer_id);
                    tray::refresh_tray_global();
                    notify_online_peers_changed(state).await;

                    debug!("Peer {} disconnected", peer_id);
                }

                // Readiness events (protocol-agnostic)
                // PeerReady indicates gossipsub subscription - this is "truly connected"
                NetworkEvent::PeerReady { ref peer_id } => {
                    // Update ready_peers - used for message routing
                    {
                        let mut ready = state.ready_peers.write().await;
                        ready.insert(peer_id.clone());
                    }
                    tray::refresh_tray_global();
                    notify_online_peers_changed(state).await;

                    // Decrement pending dials and notify if all done
                    if let Ok(prev) = state.pending_dials.fetch_update(
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                        |n| (n > 0).then_some(n - 1),
                    ) {
                        if prev == 1 {
                            state.dials_complete_notify.notify_waiters();
                        }
                    }

                    // When a peer becomes ready, we request sync from them.
                    // This is bi-directional: both peers request sync from each other.
                    // This ensures both sides receive any missed messages.
                    if state.is_peer_paired(peer_id).await {
                        debug!("Peer {} is paired and ready, requesting sync", peer_id);
                        if let Err(e) = network_cmd_tx
                            .send(NetworkCommand::RequestSync {
                                peer_id: peer_id.clone(),
                            })
                            .await
                        {
                            warn!("Failed to send sync request to {}: {}", peer_id, e);
                        }
                    }

                    debug!("Peer {} now ready (gossipsub subscribed)", peer_id);
                }

                NetworkEvent::PeerNotReady { ref peer_id } => {
                    // Remove from ready_peers and path types - no longer able to receive messages
                    {
                        let mut ready = state.ready_peers.write().await;
                        ready.remove(peer_id);
                    }
                    state.peer_connection_types.write().await.remove(peer_id);
                    tray::refresh_tray_global();
                    notify_online_peers_changed(state).await;

                    debug!("Peer {} no longer ready", peer_id);
                }

                NetworkEvent::PeerConnectionTypeChanged {
                    peer_id,
                    connection_type,
                } => {
                    let changed = {
                        let mut types = state.peer_connection_types.write().await;
                        let prev = types.insert(peer_id.clone(), connection_type);
                        prev != Some(connection_type)
                    };
                    if changed {
                        debug!("Peer {} connection type -> {:?}", peer_id, connection_type);
                        notify_online_peers_changed(state).await;
                    }
                }

                NetworkEvent::PairingRequestReceived {
                    session_id,
                    peer_id,
                    request,
                } => {
                    // Capture peer addresses NOW before mDNS can expire during pairing flow
                    let peer_addresses = {
                        let discovered = state.discovered_peers.read().await;
                        discovered
                            .iter()
                            .find(|p| p.peer_id == peer_id)
                            .map(|p| p.addresses.clone())
                            .unwrap_or_default()
                    };

                    // Store the initiator's public key for ECDH key derivation later
                    let session =
                        security::PairingSession::new(session_id.clone(), peer_id.clone(), false)
                            .with_peer_name(request.device_name.clone())
                            .with_peer_public_key(request.public_key.clone())
                            .with_peer_addresses(peer_addresses);

                    let mut sessions = state.pairing_sessions.write().await;
                    // Clean up expired sessions and superseded incoming requests from the same peer
                    #[cfg(target_os = "android")]
                    let mut stale_notifications: Vec<String> = Vec::new();
                    sessions.retain(|s| {
                        let expired = s.is_expired();
                        let superseded = !s.is_initiator
                            && s.peer_id == peer_id
                            && s.state == security::PairingState::Initiated;
                        #[cfg(target_os = "android")]
                        if (expired || superseded) && !s.is_initiator {
                            stale_notifications.push(s.session_id.clone());
                        }
                        !expired && !superseded
                    });
                    sessions.push(session);
                    drop(sessions);

                    #[cfg(target_os = "android")]
                    {
                        for old_id in stale_notifications {
                            android_bridge::cancel_pairing_notification(&old_id);
                        }
                        let ui_ready = sync_core::app().is_some()
                            && *state.is_foreground.read().await
                            && *state.vault_status.read().await == VaultStatus::Unlocked;
                        if !ui_ready {
                            android_bridge::notify_pairing_request(&session_id, &request.device_name);
                        }
                    }

                    #[cfg(desktop)]
                    if let Some(app) = sync_core::app() {
                        show_main_window(app);
                    }

                    let _ = sync_core::emit(
                        "pairing-request",
                        serde_json::json!({
                            "sessionId": session_id,
                            "peerId": peer_id,
                            "deviceName": request.device_name,
                        }),
                    );
                }

                NetworkEvent::PairingPinReady {
                    session_id,
                    pin,
                    peer_device_name,
                    peer_public_key,
                } => {
                    let mut sessions = state.pairing_sessions.write().await;
                    if let Some(session) = sessions.iter_mut().find(|s| s.session_id == session_id)
                    {
                        session.pin = Some(pin.clone());
                        session.peer_name = Some(peer_device_name.clone());
                        session.peer_public_key = Some(peer_public_key); // Store for ECDH
                        session.state = security::PairingState::AwaitingPinConfirmation;
                    }
                    let _ = sync_core::emit(
                        "pairing-pin",
                        serde_json::json!({
                            "sessionId": session_id,
                            "pin": pin,
                            "peerDeviceName": peer_device_name,
                        }),
                    );
                }

                NetworkEvent::PairingComplete {
                    session_id,
                    peer_id,
                    device_name,
                } => {
                    // Get the device name, peer's public key, and cached addresses from the session
                    let final_device_name: String;
                    let peer_public_key: Option<Vec<u8>>;
                    let session_peer_addresses: Vec<String>;
                    {
                        let mut sessions = state.pairing_sessions.write().await;
                        if let Some(session) =
                            sessions.iter_mut().find(|s| s.session_id == session_id)
                        {
                            session.state = security::PairingState::Completed;
                            // Use the peer_name from session if available
                            final_device_name = session.peer_name.clone().unwrap_or_else(|| {
                                if device_name == "Unknown" {
                                    "Unknown Device".to_string()
                                } else {
                                    device_name.clone()
                                }
                            });
                            peer_public_key = session.peer_public_key.clone();
                            // Use cached addresses from session (captured at pairing start, before mDNS could expire)
                            session_peer_addresses = session.peer_addresses.clone();
                        } else {
                            final_device_name = device_name.clone();
                            peer_public_key = None;
                            session_peer_addresses = Vec::new();
                        }
                    }

                    // Derive shared secret using ECDH
                    let shared_secret = if let Some(peer_pubkey) = peer_public_key {
                        let device_identity = state.device_identity.read().await;
                        if let Some(ref identity) = *device_identity {
                            if let Some(ref our_private_key) = identity.private_key {
                                match security::derive_shared_secret(our_private_key, &peer_pubkey)
                                {
                                    Ok(derived) => derived,
                                    Err(e) => {
                                        error!("Failed to derive shared secret: {}", e);
                                        let _ = sync_core::emit(
                                            "pairing-failed",
                                            serde_json::json!({
                                                "sessionId": session_id,
                                                "error": "Failed to derive shared secret",
                                            }),
                                        );
                                        continue;
                                    }
                                }
                            } else {
                                error!("No private key available for ECDH derivation");
                                let _ = sync_core::emit(
                                    "pairing-failed",
                                    serde_json::json!({
                                        "sessionId": session_id,
                                        "error": "Device identity incomplete",
                                    }),
                                );
                                continue;
                            }
                        } else {
                            error!("No device identity for ECDH derivation");
                            let _ = sync_core::emit(
                                "pairing-failed",
                                serde_json::json!({
                                    "sessionId": session_id,
                                    "error": "Device identity not found",
                                }),
                            );
                            continue;
                        }
                    } else {
                        error!("No peer public key for ECDH derivation");
                        let _ = sync_core::emit(
                            "pairing-failed",
                            serde_json::json!({
                                "sessionId": session_id,
                                "error": "Peer public key missing",
                            }),
                        );
                        continue;
                    };

                    // Use addresses cached in session (captured at pairing start, survives mDNS expiry)
                    // Fall back to discovered_peers lookup only if session didn't have addresses
                    let last_known_addresses = if !session_peer_addresses.is_empty() {
                        session_peer_addresses
                    } else {
                        // Fallback: try discovered_peers (may be empty if mDNS expired)
                        let discovered = state.discovered_peers.read().await;
                        discovered
                            .iter()
                            .find(|p| p.peer_id == peer_id)
                            .map(|p| p.addresses.clone())
                            .unwrap_or_default()
                    };

                    // Add to paired peers (with duplicate check)
                    let paired_peer = storage::PairedPeer {
                        peer_id: peer_id.clone(),
                        device_name: final_device_name.clone(),
                        shared_secret,
                        paired_at: Utc::now(),
                        last_seen: Some(Utc::now()),
                        last_known_addresses,
                    };

                    // Add to paired peers (release lock before flushing to avoid deadlock)
                    let added = {
                        let mut peers = state.paired_peers.write().await;
                        if !peers.iter().any(|p| p.peer_id == peer_id) {
                            peers.push(paired_peer);
                            true
                        } else {
                            false
                        }
                    };

                    // Flush-on-write: persist paired peers immediately
                    if added {
                        if let Err(e) = state.flush_paired_peers().await {
                            warn!("Failed to flush paired peers: {}", e);
                        }
                    }

                    // Remove from discovered peers since they're now paired
                    {
                        let mut discovered = state.discovered_peers.write().await;
                        discovered.retain(|p| p.peer_id != peer_id);
                    }

                    // Authorize peer for SYNC_ALPN / FILE_ALPN and open sync stream
                    let _ = network_cmd_tx
                        .send(NetworkCommand::AddTrustedPeer {
                            peer_id: peer_id.clone(),
                        })
                        .await;

                    let _ = sync_core::emit(
                        "pairing-complete",
                        serde_json::json!({
                            "sessionId": session_id,
                            "peerId": peer_id,
                            "deviceName": final_device_name,
                        }),
                    );
                    #[cfg(target_os = "android")]
                    android_bridge::cancel_pairing_notification(&session_id);
                    tray::refresh_tray_global();
                    notify_online_peers_changed(state).await;
                }

                NetworkEvent::PairingFailed { session_id, error } => {
                    let mut sessions = state.pairing_sessions.write().await;
                    if let Some(session) = sessions.iter_mut().find(|s| s.session_id == session_id)
                    {
                        session.state = security::PairingState::Failed(error.clone());
                    }
                    #[cfg(target_os = "android")]
                    android_bridge::cancel_pairing_notification(&session_id);
                    let _ = sync_core::emit(
                        "pairing-failed",
                        serde_json::json!({
                            "sessionId": session_id,
                            "error": error,
                        }),
                    );
                }

                NetworkEvent::OutboundPairingFailed { peer_id, error } => {
                    // Find active pairing session for this peer
                    let session_id = {
                        let sessions = state.pairing_sessions.read().await;
                        sessions
                            .iter()
                            .find(|s| {
                                s.peer_id == peer_id
                                    && matches!(s.state, security::PairingState::Initiated)
                            })
                            .map(|s| s.session_id.clone())
                    };
                    if let Some(session_id) = session_id {
                        let mut sessions = state.pairing_sessions.write().await;
                        if let Some(session) =
                            sessions.iter_mut().find(|s| s.session_id == session_id)
                        {
                            session.state = security::PairingState::Failed(error.clone());
                        }
                        drop(sessions);
                        let _ = sync_core::emit(
                            "pairing-failed",
                            serde_json::json!({
                                "sessionId": session_id,
                                "error": error,
                            }),
                        );
                    }
                }

                NetworkEvent::ClipboardReceived(msg) => {
                    // Safety check: ignore our own messages (belt-and-suspenders)
                    let my_device_id = state
                        .device_identity
                        .read()
                        .await
                        .as_ref()
                        .map(|i| i.device_id.clone());
                    if my_device_id.as_ref() == Some(&msg.origin_device_id) {
                        debug!("Ignoring clipboard message from self");
                        continue;
                    }

                    // Check if from paired peer
                    let paired_peers = state.paired_peers.read().await;

                    // Find the peer's shared secret
                    // Try decrypting with each paired peer's secret until one succeeds
                    let mut decrypted_successfully = false;
                    for peer in paired_peers.iter() {
                        match security::decrypt_content(&msg.encrypted_content, &peer.shared_secret)
                        {
                            Ok(decrypted) => {
                                // Verify hash (of the raw bytes: text and images alike)
                                if security::hash_bytes(&decrypted) != msg.content_hash {
                                    continue;
                                }
                                decrypted_successfully = true;
                                if let Some(name) = msg.file_name.as_deref() {
                                    save_received_file(
                                        &state,
                                        name,
                                        msg.content_type.as_deref(),
                                        &decrypted,
                                        &msg.origin_device_name,
                                    )
                                    .await;
                                    break;
                                }
                                let Some(content) =
                                    ClipContent::from_wire(msg.content_type.as_deref(), decrypted)
                                else {
                                    warn!(
                                        "Unsupported clipboard content from {}: {:?}",
                                        msg.origin_device_name, msg.content_type
                                    );
                                    break;
                                };

                                apply_received_content(
                                    &state,
                                    &clipboard_monitor,
                                    &content,
                                    &msg.origin_device_name,
                                )
                                .await;

                                if content.is_clear() {
                                    let _ = sync_core::emit("clipboard-cleared", msg.origin_device_name.clone());
                                } else {
                                    // Add to history (always, even for duplicates - moved to front)
                                    state.remember_image(&content).await;
                                    let entry = ClipboardEntry::for_content(
                                        &content,
                                        msg.timestamp,
                                        &msg.origin_device_id,
                                        &msg.origin_device_name,
                                        false,
                                    );
                                    state.add_clipboard_entry(entry.clone()).await;
                                    let _ = sync_core::emit("clipboard-received", entry);
                                    tray::refresh_tray_global();
                                }
                                break;
                            }
                            Err(_) => continue,
                        }
                    }

                    if !decrypted_successfully && !paired_peers.is_empty() {
                        tracing::warn!(
                            "Failed to decrypt clipboard message from {} - no paired peer could decrypt it",
                            msg.origin_device_name
                        );
                    }
                }

                NetworkEvent::ClipboardSent { id, peer_count } => {
                    let _ = sync_core::emit(
                        "clipboard-broadcast",
                        serde_json::json!({
                            "id": id,
                            "peerCount": peer_count,
                        }),
                    );
                }

                NetworkEvent::ClipboardSendFailed { id, reason } => {
                    warn!("Clipboard {} was not delivered: {}", id, reason);
                    let _ = sync_core::emit(
                        "clipboard-send-failed",
                        serde_json::json!({
                            "id": id,
                            "reason": reason,
                        }),
                    );
                }

                NetworkEvent::Error(error) => {
                    let _ = sync_core::emit("network-error", error);
                }

                // Sync Protocol Events - For offline message delivery
                NetworkEvent::SyncRequestReceived { peer_id } => {
                    // A peer requested sync from us - respond with our buffered hashes
                    // plus recent persisted local text entries (so sync survives restarts).

                    // Security: verify peer is paired
                    if !state.is_peer_paired(&peer_id).await {
                        warn!("Ignoring SyncRequest from unpaired peer: {}", peer_id);
                        continue;
                    }

                    let now = Utc::now();
                    let ttl = chrono::Duration::seconds(state::SYNC_TTL_SECONDS);

                    // Get buffered messages for this peer (filtered by TTL, includes images)
                    let buffer = state.get_buffer_for_peer(&peer_id).await;
                    let mut by_hash: std::collections::HashMap<String, chrono::DateTime<Utc>> =
                        std::collections::HashMap::new();

                    for msg in buffer {
                        by_hash
                            .entry(msg.content_hash)
                            .and_modify(|ts| {
                                if msg.timestamp > *ts {
                                    *ts = msg.timestamp;
                                }
                            })
                            .or_insert(msg.timestamp);
                    }

                    // Also collect persisted local text entries within 24h TTL
                    {
                        let history = state.clipboard_history.read().await;
                        for entry in history.iter() {
                            if entry.is_local
                                && entry.content_type.is_none()
                                && now.signed_duration_since(entry.timestamp) < ttl
                            {
                                by_hash
                                    .entry(entry.content_hash.clone())
                                    .and_modify(|ts| {
                                        if entry.timestamp > *ts {
                                            *ts = entry.timestamp;
                                        }
                                    })
                                    .or_insert(entry.timestamp);
                            }
                        }
                    }

                    // Sort newest-first and cap at SYNC_MAX_BUFFER_SIZE
                    let mut hashes: Vec<network::protocol::MessageHash> = by_hash
                        .into_iter()
                        .map(|(hash, timestamp)| network::protocol::MessageHash { hash, timestamp })
                        .collect();
                    hashes.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
                    hashes.truncate(state::SYNC_MAX_BUFFER_SIZE);

                    debug!(
                        "Responding to SyncRequest from {} with {} hashes",
                        peer_id,
                        hashes.len()
                    );

                    // Send hash list response
                    if let Err(e) = network_cmd_tx
                        .send(NetworkCommand::SendHashListResponse {
                            peer_id: peer_id.clone(),
                            hashes,
                        })
                        .await
                    {
                        error!("Failed to send HashListResponse to {}: {}", peer_id, e);
                    }
                }

                NetworkEvent::SyncContentRequestReceived { peer_id, hash } => {
                    // A peer requested specific content by hash - respond with the message.

                    // Security: verify peer is paired
                    if !state.is_peer_paired(&peer_id).await {
                        warn!("Ignoring ContentRequest from unpaired peer: {}", peer_id);
                        continue;
                    }

                    // Find the message in this peer's buffer first (covers images & recent sends)
                    if let Some(message) =
                        state.find_message_for_peer_by_hash(&peer_id, &hash).await
                    {
                        debug!(
                            "Responding to ContentRequest from {} for hash {}",
                            peer_id,
                            &hash[..8.min(hash.len())]
                        );

                        // Send content response
                        if let Err(e) = network_cmd_tx
                            .send(NetworkCommand::SendContentResponse {
                                peer_id: peer_id.clone(),
                                message,
                            })
                            .await
                        {
                            error!("Failed to send ContentResponse to {}: {}", peer_id, e);
                        } else {
                            // Remove from buffer after successful send
                            state
                                .remove_buffered_message_for_peer(&peer_id, &hash)
                                .await;
                        }
                    } else {
                        // Fallback to persisted local text entries within 24h TTL
                        let now = Utc::now();
                        let ttl = chrono::Duration::seconds(state::SYNC_TTL_SECONDS);
                        let history_entry = {
                            let history = state.clipboard_history.read().await;
                            history
                                .iter()
                                .find(|entry| {
                                    entry.content_hash == hash
                                        && entry.is_local
                                        && entry.content_type.is_none()
                                        && now.signed_duration_since(entry.timestamp) < ttl
                                })
                                .cloned()
                        };

                        if let Some(entry) = history_entry {
                            let shared_secret = {
                                let peers = state.paired_peers.read().await;
                                peers
                                    .iter()
                                    .find(|p| p.peer_id == peer_id)
                                    .map(|p| p.shared_secret.clone())
                            };

                            if let Some(secret) = shared_secret {
                                match security::encrypt_content(
                                    entry.content.as_bytes(),
                                    &secret,
                                ) {
                                    Ok(encrypted_content) => {
                                        let message = ClipboardMessage {
                                            id: uuid::Uuid::new_v4().to_string(),
                                            content_hash: entry.content_hash,
                                            encrypted_content,
                                            timestamp: entry.timestamp,
                                            origin_device_id: entry.origin_device_id,
                                            origin_device_name: entry.origin_device_name,
                                            content_type: None,
                                            file_name: None,
                                        };

                                        debug!(
                                            "Responding to ContentRequest from {} for hash {} (from history)",
                                            peer_id,
                                            &hash[..8.min(hash.len())]
                                        );

                                        if let Err(e) = network_cmd_tx
                                            .send(NetworkCommand::SendContentResponse {
                                                peer_id: peer_id.clone(),
                                                message,
                                            })
                                            .await
                                        {
                                            error!(
                                                "Failed to send ContentResponse to {}: {}",
                                                peer_id, e
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        error!(
                                            "Failed to encrypt history entry for peer {}: {}",
                                            peer_id, e
                                        );
                                    }
                                }
                            } else {
                                warn!(
                                    "Cannot send ContentResponse to {}: paired peer secret not found",
                                    peer_id
                                );
                            }
                        } else {
                            warn!(
                                "ContentRequest from {} for unknown hash {} (not in buffer or recent history)",
                                peer_id,
                                &hash[..8.min(hash.len())]
                            );
                        }
                    }
                }

                NetworkEvent::SyncHashListReceived { peer_id, hashes } => {
                    // We received a list of hashes available from a peer.
                    // Compare against our clipboard history and request missing content.

                    // Security: verify peer is paired
                    if !state.is_peer_paired(&peer_id).await {
                        warn!(
                            "Ignoring SyncHashListReceived from unpaired peer: {}",
                            peer_id
                        );
                        continue;
                    }

                    if hashes.is_empty() {
                        debug!("No sync messages available from peer {}", peer_id);
                        continue;
                    }

                    // Find hashes we don't have in our history
                    let needed_hashes: Vec<String> = {
                        let history = state.clipboard_history.read().await;
                        let our_hashes: std::collections::HashSet<&str> = history
                            .iter()
                            .map(|entry| entry.content_hash.as_str())
                            .collect();

                        hashes
                            .into_iter()
                            .filter(|h| !our_hashes.contains(h.hash.as_str()))
                            .map(|h| h.hash)
                            .collect()
                    };

                    if !needed_hashes.is_empty() {
                        info!(
                            "Requesting {} missing messages from peer {}",
                            needed_hashes.len(),
                            peer_id
                        );

                        // Request content for each missing hash
                        for hash in needed_hashes {
                            if let Err(e) = network_cmd_tx
                                .send(NetworkCommand::RequestContent {
                                    peer_id: peer_id.clone(),
                                    hash,
                                })
                                .await
                            {
                                error!("Failed to send ContentRequest: {}", e);
                            }
                        }
                    } else {
                        debug!(
                            "No missing messages from peer {} (already have all)",
                            peer_id
                        );
                    }
                }

                NetworkEvent::SyncContentReceived { peer_id, message } => {
                    // We received full content for a hash we requested.
                    // Decrypt, verify, and add to clipboard history.

                    // Security: verify peer is paired
                    if !state.is_peer_paired(&peer_id).await {
                        warn!(
                            "Ignoring SyncContentReceived from unpaired peer: {}",
                            peer_id
                        );
                        continue;
                    }

                    // Try to decrypt with paired peer's shared secret
                    let paired_peers = state.paired_peers.read().await;

                    // Find the peer and decrypt
                    if let Some(peer) = paired_peers.iter().find(|p| p.peer_id == peer_id) {
                        match security::decrypt_content(
                            &message.encrypted_content,
                            &peer.shared_secret,
                        ) {
                            Ok(decrypted) => {
                                if security::hash_bytes(&decrypted) != message.content_hash {
                                    warn!("Hash mismatch in synced message from {}", peer_id);
                                } else if let Some(content) = ClipContent::from_wire(
                                    message.content_type.as_deref(),
                                    decrypted,
                                ) {
                                    let hash = message.content_hash.clone();
                                    // Check deduplication - don't apply if already in history
                                    let already_has = {
                                        let history = state.clipboard_history.read().await;
                                        history.iter().any(|entry| entry.content_hash == hash)
                                    };

                                    if content.is_clear() {
                                        debug!("Ignoring synced clear message");
                                    } else if !already_has {
                                        let latest_ts = state
                                            .clipboard_history
                                            .read()
                                            .await
                                            .first()
                                            .map(|e| e.timestamp);

                                        if state::should_apply_synced_to_clipboard(
                                            message.timestamp,
                                            Utc::now(),
                                            latest_ts,
                                        ) {
                                            apply_received_content(
                                                &state,
                                                &clipboard_monitor,
                                                &content,
                                                &message.origin_device_name,
                                            )
                                            .await;
                                        } else {
                                            debug!(
                                                "Synced clipboard {} added to history only (not overwriting active clipboard)",
                                                &hash[..8.min(hash.len())]
                                            );
                                        }

                                        state.remember_image(&content).await;
                                        // Add to history with correct timestamp
                                        let entry = ClipboardEntry::for_content(
                                            &content,
                                            message.timestamp,
                                            &message.origin_device_id,
                                            &message.origin_device_name,
                                            false,
                                        );
                                        state.add_clipboard_entry(entry.clone()).await;
                                        let _ =
                                            sync_core::emit("clipboard-received", entry);
                                        tray::refresh_tray_global();

                                        info!(
                                            "Synced clipboard from {} (hash: {})",
                                            message.origin_device_name,
                                            &hash[..8.min(hash.len())]
                                        );
                                    } else {
                                        debug!("Synced message already in history (deduplicated)");
                                    }
                                } else {
                                    warn!("Unsupported synced content from {}", peer_id);
                                }
                            }
                            Err(e) => {
                                error!("Failed to decrypt synced content from {}: {}", peer_id, e);
                            }
                        }
                    } else {
                        warn!("Received sync content from unknown peer: {}", peer_id);
                    }
                }
            }
        }
    });

    start_guard.armed = false;
    info!("Network services started successfully");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_idle_expired;
    use std::time::Duration;

    #[test]
    fn is_idle_expired_respects_threshold_and_zero() {
        assert!(!is_idle_expired(Duration::from_secs(59), 1));
        assert!(is_idle_expired(Duration::from_secs(60), 1));
        assert!(!is_idle_expired(Duration::from_secs(3600), 0));
    }
}
