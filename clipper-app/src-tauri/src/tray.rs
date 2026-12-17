//! System tray support (desktop only)
//!
//! This module provides system tray functionality for desktop platforms.
//! On mobile platforms (Android/iOS), all functions are no-ops.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use tauri::{
        menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
        tray::{TrayIcon, TrayIconBuilder},
        AppHandle, Emitter, Manager, Wry,
    };
    use tracing::info;

    use crate::state::AppState;
    use crate::storage::save_settings;
    use crate::vault::VaultStatus;

    struct TrayHandles {
        app: AppHandle,
        tray_icon: TrayIcon<Wry>,
        recent_ids: Mutex<Vec<String>>,
        transfer_items: Mutex<Vec<MenuItem<Wry>>>,
        is_ru: Mutex<bool>,
        global_shortcut: Mutex<String>,
    }

    static TRAY_HANDLES: OnceLock<TrayHandles> = OnceLock::new();

    struct RecentEntry {
        id: String,
        content: String,
        content_type: Option<String>,
    }

    struct TraySnapshot {
        language: String,
        sync_enabled: bool,
        global_shortcut: String,
        connected_peer_names: Vec<String>,
        vault_unlocked: bool,
        recent_entries: Vec<RecentEntry>,
        active_transfers: Vec<crate::transfer::TransferProgress>,
        available_update_version: Option<String>,
    }

    pub fn resolve_is_ru(language: &str) -> bool {
        match language {
            "ru" => true,
            "en" => false,
            _ => tauri_plugin_os::locale().is_some_and(|l| l.to_ascii_lowercase().starts_with("ru")),
        }
    }

    fn show_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Показать Clipper"
        } else {
            "Show Clipper"
        }
    }

    fn send_file_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Отправить файл…"
        } else {
            "Send File…"
        }
    }

    fn drop_window_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Приёмное окно"
        } else {
            "Drop Zone"
        }
    }

    fn open_files_dir_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Открыть папку загрузки"
        } else {
            "Open Downloads Folder"
        }
    }

    fn status_label(is_ru: bool, connected_peer_names: &[String]) -> String {
        match connected_peer_names.len() {
            0 => {
                if is_ru {
                    "Нет подключённых устройств".to_string()
                } else {
                    "No connected devices".to_string()
                }
            }
            1 => {
                if is_ru {
                    format!("Подключено: {}", connected_peer_names[0])
                } else {
                    format!("Connected: {}", connected_peer_names[0])
                }
            }
            n => {
                if is_ru {
                    format!("Подключено устройств: {}", n)
                } else {
                    format!("Connected devices: {}", n)
                }
            }
        }
    }

    fn sync_label(is_ru: bool, sync_enabled: bool) -> &'static str {
        match (is_ru, sync_enabled) {
            (true, true) => "Автосинхронизация: Вкл",
            (true, false) => "Автосинхронизация: Выкл",
            (false, true) => "Auto Sync: On",
            (false, false) => "Auto Sync: Off",
        }
    }

    fn recent_menu_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Недавнее"
        } else {
            "Recent"
        }
    }

    fn settings_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Настройки…"
        } else {
            "Settings…"
        }
    }

    fn update_available_label(is_ru: bool, version: &str) -> String {
        if is_ru {
            format!("Обновить до v{}…", version)
        } else {
            format!("Update to v{}…", version)
        }
    }

    fn quit_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Выход"
        } else {
            "Quit"
        }
    }

    fn format_shortcut_display(shortcut: &str) -> String {
        let trimmed = shortcut.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let parts: Vec<&str> = trimmed
            .split('+')
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.is_empty() {
            return String::new();
        }

        if cfg!(target_os = "macos") {
            let mut out = String::new();
            for part in parts {
                match part.to_ascii_lowercase().as_str() {
                    "commandorcontrol" | "cmdorctrl" | "command" | "cmd" | "super" | "meta" => {
                        out.push('⌘');
                    }
                    "control" | "ctrl" => out.push('⌃'),
                    "alt" | "option" => out.push('⌥'),
                    "shift" => out.push('⇧'),
                    _ => out.push_str(&format_key_token(part)),
                }
            }
            out
        } else {
            let formatted: Vec<String> = parts
                .into_iter()
                .map(|part| match part.to_ascii_lowercase().as_str() {
                    "commandorcontrol" | "cmdorctrl" | "control" | "ctrl" => "Ctrl".to_string(),
                    "alt" | "option" => "Alt".to_string(),
                    "shift" => "Shift".to_string(),
                    "super" | "meta" | "command" | "cmd" => "Super".to_string(),
                    _ => format_key_token(part),
                })
                .collect();
            formatted.join("+")
        }
    }

    fn format_key_token(part: &str) -> String {
        let stripped = part
            .strip_prefix("Key")
            .or_else(|| part.strip_prefix("Digit"))
            .unwrap_or(part);
        if stripped.len() == 1 {
            stripped.to_ascii_uppercase()
        } else {
            stripped.to_string()
        }
    }

    fn tooltip_label(is_ru: bool, shortcut: &str) -> String {
        let formatted = format_shortcut_display(shortcut);
        if formatted.is_empty() {
            "Clipper".to_string()
        } else if is_ru {
            format!("Clipper — {} чтобы открыть", formatted)
        } else {
            format!("Clipper — {} to open", formatted)
        }
    }

    fn truncate_chars(text: &str, max_chars: usize) -> String {
        let mut chars = text.chars();
        let prefix: String = chars.by_ref().take(max_chars).collect();
        if chars.next().is_some() {
            format!("{}…", prefix)
        } else {
            prefix
        }
    }

    pub(crate) fn tooltip_with_transfers(
        is_ru: bool,
        shortcut: &str,
        transfers: &[crate::transfer::TransferProgress],
    ) -> String {
        if let Some(summary) = tray_title_for_transfers(transfers) {
            format!("Clipper — {}", summary)
        } else {
            tooltip_label(is_ru, shortcut)
        }
    }

    pub(crate) fn tray_title_for_transfers(
        transfers: &[crate::transfer::TransferProgress],
    ) -> Option<String> {
        const MIN_TRAY_TITLE_BYTES: u64 = 2 * 1024 * 1024;
        let mut has_send = false;
        let mut has_receive = false;
        let mut sum_bytes: u128 = 0;
        let mut sum_total: u128 = 0;
        for t in transfers {
            if (t.status == "active" || t.status == "waiting") && t.total >= MIN_TRAY_TITLE_BYTES {
                if t.direction == "send" {
                    has_send = true;
                } else {
                    has_receive = true;
                }
                sum_bytes += t.bytes as u128;
                sum_total += t.total as u128;
            }
        }
        if !has_send && !has_receive {
            return None;
        }
        let arrow = match (has_send, has_receive) {
            (true, false) => "↑",
            (false, true) => "↓",
            _ => "⇅",
        };
        let pct = if sum_bytes >= sum_total {
            100
        } else {
            ((sum_bytes * 100) / sum_total.max(1)).min(99) as u64
        };
        Some(format!("{} {}%", arrow, pct))
    }

    pub(crate) fn format_transfer_menu_label(
        t: &crate::transfer::TransferProgress,
        is_ru: bool,
    ) -> String {
        let arrow = if t.direction == "send" { "↑" } else { "↓" };
        let short_name = truncate_chars(&t.name, 28);
        if t.status == "waiting" {
            format!(
                "{} {} · {}",
                arrow,
                short_name,
                if is_ru { "Ожидание…" } else { "Waiting…" }
            )
        } else {
            let pct = ((t.bytes as u128 * 100) / (t.total as u128).max(1)).min(100) as u64;
            let done_mb = t.bytes as f64 / (1024.0 * 1024.0);
            let total_mb = t.total as f64 / (1024.0 * 1024.0);
            format!(
                "{} {} · {}% ({:.1}/{:.1} {})",
                arrow,
                short_name,
                pct,
                done_mb,
                total_mb,
                if is_ru { "МБ" } else { "MB" }
            )
        }
    }

    fn format_recent_label(content: &str, content_type: Option<&str>, is_ru: bool) -> String {
        if content_type.is_some() {
            let prefix = if is_ru { "[Изображение]" } else { "[Image]" };
            let desc = content.trim();
            if desc.is_empty() {
                return prefix.to_string();
            }
            return format!("{} {}", prefix, truncate_chars(desc, 36));
        }

        let single_line = content.split_whitespace().collect::<Vec<_>>().join(" ");
        if single_line.is_empty() {
            if is_ru { "(пусто)" } else { "(empty)" }.to_string()
        } else {
            truncate_chars(&single_line, 42)
        }
    }

    async fn collect_tray_snapshot(app: &AppHandle) -> TraySnapshot {
        let state = app.state::<AppState>();
        let (language, sync_enabled, global_shortcut) = {
            let settings = state.settings.read().await;
            (
                settings.language.clone(),
                settings.auto_sync_enabled,
                settings.global_shortcut.clone(),
            )
        };
        let connected_peer_names = {
            let ready = state.ready_peers.read().await.clone();
            let paired = state.paired_peers.read().await;
            paired
                .iter()
                .filter(|p| ready.contains(&p.peer_id))
                .map(|p| p.device_name.clone())
                .collect::<Vec<_>>()
        };
        let vault_unlocked = *state.vault_status.read().await == VaultStatus::Unlocked
            && state
                .vault_manager
                .read()
                .await
                .as_ref()
                .is_some_and(|m| m.is_open());
        let recent_entries = if vault_unlocked {
            let history = state.clipboard_history.read().await;
            history
                .iter()
                .take(5)
                .map(|e| RecentEntry {
                    id: e.id.clone(),
                    content: e.content.clone(),
                    content_type: e.content_type.clone(),
                })
                .collect()
        } else {
            Vec::new()
        };

        let active_transfers = crate::transfer::active_transfers();
        let available_update_version = crate::updater::available_version();

        TraySnapshot {
            language,
            sync_enabled,
            global_shortcut,
            connected_peer_names,
            vault_unlocked,
            recent_entries,
            active_transfers,
            available_update_version,
        }
    }

    fn build_tray_menu(
        app: &AppHandle,
        snapshot: &TraySnapshot,
    ) -> tauri::Result<(Menu<Wry>, Vec<String>, Vec<MenuItem<Wry>>, String)> {
        let is_ru = resolve_is_ru(&snapshot.language);
        let shortcut = snapshot.global_shortcut.trim();
        let accel = (!shortcut.is_empty()).then_some(shortcut);

        let show_item = match MenuItem::with_id(app, "show", show_label(is_ru), true, accel) {
            Ok(item) => item,
            Err(_) => MenuItem::with_id(app, "show", show_label(is_ru), true, None::<&str>)?,
        };
        let send_file_item =
            MenuItem::with_id(app, "send_file", send_file_label(is_ru), true, None::<&str>)?;
        let drop_window_item =
            MenuItem::with_id(app, "drop_window", drop_window_label(is_ru), true, None::<&str>)?;
        let open_files_item = MenuItem::with_id(
            app,
            "open_files_dir",
            open_files_dir_label(is_ru),
            true,
            None::<&str>,
        )?;
        let sep1 = PredefinedMenuItem::separator(app)?;
        let status_item = MenuItem::with_id(
            app,
            "status",
            status_label(is_ru, &snapshot.connected_peer_names),
            false,
            None::<&str>,
        )?;
        let sync_item = MenuItem::with_id(
            app,
            "sync_toggle",
            sync_label(is_ru, snapshot.sync_enabled),
            true,
            None::<&str>,
        )?;
        let sep2 = PredefinedMenuItem::separator(app)?;

        let mut recent_ids = Vec::new();
        let mut recent_items: Vec<MenuItem<Wry>> = Vec::new();
        if !snapshot.vault_unlocked {
            recent_items.push(MenuItem::with_id(
                app,
                "recent_locked",
                if is_ru {
                    "Хранилище заблокировано"
                } else {
                    "Vault locked"
                },
                false,
                None::<&str>,
            )?);
        } else if snapshot.recent_entries.is_empty() {
            recent_items.push(MenuItem::with_id(
                app,
                "recent_empty",
                if is_ru { "Пусто" } else { "Empty" },
                false,
                None::<&str>,
            )?);
        } else {
            for (i, entry) in snapshot.recent_entries.iter().enumerate() {
                recent_ids.push(entry.id.clone());
                let label = format_recent_label(
                    &entry.content,
                    entry.content_type.as_deref(),
                    is_ru,
                );
                recent_items.push(MenuItem::with_id(
                    app,
                    format!("recent_{}", i),
                    label,
                    true,
                    None::<&str>,
                )?);
            }
        }
        let recent_refs: Vec<&dyn IsMenuItem<Wry>> = recent_items
            .iter()
            .map(|item| item as &dyn IsMenuItem<Wry>)
            .collect();
        let recent_submenu =
            Submenu::with_items(app, recent_menu_label(is_ru), true, &recent_refs)?;

        let sep3 = PredefinedMenuItem::separator(app)?;
        let update_item = snapshot
            .available_update_version
            .as_deref()
            .map(|ver| {
                MenuItem::with_id(
                    app,
                    "update_available",
                    update_available_label(is_ru, ver),
                    true,
                    None::<&str>,
                )
            })
            .transpose()?;
        let settings_item =
            MenuItem::with_id(app, "open_settings", settings_label(is_ru), true, None::<&str>)?;
        let quit_item = MenuItem::with_id(app, "quit", quit_label(is_ru), true, None::<&str>)?;

        let mut transfer_items: Vec<MenuItem<Wry>> = Vec::new();
        if !snapshot.active_transfers.is_empty() {
            for (i, t) in snapshot.active_transfers.iter().take(3).enumerate() {
                transfer_items.push(MenuItem::with_id(
                    app,
                    format!("transfer_{}", i),
                    format_transfer_menu_label(t, is_ru),
                    true,
                    None::<&str>,
                )?);
            }
        }

        let mut menu_items: Vec<&dyn IsMenuItem<Wry>> = vec![
            &show_item,
            &send_file_item,
            &drop_window_item,
            &open_files_item,
            &sep1,
            &status_item,
        ];
        for item in &transfer_items {
            menu_items.push(item);
        }
        menu_items.extend_from_slice(&[&sync_item, &sep2, &recent_submenu, &sep3]);
        if let Some(ref item) = update_item {
            menu_items.push(item);
        }
        menu_items.extend_from_slice(&[&settings_item, &quit_item]);

        let menu = Menu::with_items(app, &menu_items)?;

        let tooltip = tooltip_with_transfers(is_ru, shortcut, &snapshot.active_transfers);
        Ok((menu, recent_ids, transfer_items, tooltip))
    }

    fn apply_tray_snapshot(app: &AppHandle, snapshot: &TraySnapshot) {
        let Some(handles) = TRAY_HANDLES.get() else {
            return;
        };
        match build_tray_menu(app, snapshot) {
            Ok((menu, recent_ids, transfer_items, tooltip)) => {
                if let Ok(mut guard) = handles.recent_ids.lock() {
                    *guard = recent_ids;
                }
                if let Ok(mut guard) = handles.transfer_items.lock() {
                    *guard = transfer_items;
                }
                if let Ok(mut guard) = handles.is_ru.lock() {
                    *guard = resolve_is_ru(&snapshot.language);
                }
                if let Ok(mut guard) = handles.global_shortcut.lock() {
                    *guard = snapshot.global_shortcut.clone();
                }
                if let Err(e) = handles.tray_icon.set_menu(Some(menu)) {
                    tracing::warn!("Failed to update tray menu: {}", e);
                }
                if let Err(e) = handles.tray_icon.set_tooltip(Some(tooltip)) {
                    tracing::warn!("Failed to update tray tooltip: {}", e);
                }
                #[cfg(target_os = "macos")]
                {
                    // tray-icon 0.24 ignores set_title(None) on macOS, so pass Some("") to clear.
                    let title = tray_title_for_transfers(&snapshot.active_transfers);
                    let _ = handles.tray_icon.set_title(Some(title.as_deref().unwrap_or("")));
                }
            }
            Err(e) => {
                tracing::warn!("Failed to build tray menu: {}", e);
            }
        }
    }

    pub fn refresh_tray(app: &tauri::AppHandle) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let snapshot = collect_tray_snapshot(&app).await;
            let app_for_main = app.clone();
            let _ = app.run_on_main_thread(move || {
                apply_tray_snapshot(&app_for_main, &snapshot);
            });
        });
    }

    pub fn refresh_tray_global() {
        if let Some(handles) = TRAY_HANDLES.get() {
            refresh_tray(&handles.app);
        }
    }

    pub fn on_transfer_progress() {
        static LAST_TRANSFER_TICK: Mutex<Option<Instant>> = Mutex::new(None);
        let Some(handles) = TRAY_HANDLES.get() else {
            return;
        };
        let transfers = crate::transfer::active_transfers();
        let visible_count = transfers.len().min(3);
        let current_count = handles.transfer_items.lock().map(|v| v.len()).unwrap_or(0);

        if visible_count != current_count {
            if let Ok(mut guard) = LAST_TRANSFER_TICK.lock() {
                *guard = None;
            }
            refresh_tray(&handles.app);
            return;
        }

        if visible_count == 0 {
            #[cfg(target_os = "macos")]
            {
                let _ = handles.app.run_on_main_thread(|| {
                    if let Some(h) = TRAY_HANDLES.get() {
                        let _ = h.tray_icon.set_title(Some(""));
                    }
                });
            }
            return;
        }

        let should_update = {
            let mut guard = LAST_TRANSFER_TICK.lock().unwrap();
            let now = Instant::now();
            match *guard {
                Some(last) if now.duration_since(last) < Duration::from_millis(500) => false,
                _ => {
                    *guard = Some(now);
                    true
                }
            }
        };
        if !should_update {
            return;
        }

        // Update existing menu items in-place so calling set_menu() doesn't dismiss an open NSMenu.
        let items = handles.transfer_items.lock().map(|v| v.clone()).unwrap_or_default();
        let is_ru = handles.is_ru.lock().map(|v| *v).unwrap_or(false);
        for (item, t) in items.iter().zip(transfers.iter()) {
            let _ = item.set_text(format_transfer_menu_label(t, is_ru));
        }

        #[cfg(target_os = "macos")]
        {
            let title = tray_title_for_transfers(&transfers);
            let _ = handles.app.run_on_main_thread(move || {
                if let Some(h) = TRAY_HANDLES.get() {
                    let _ = h.tray_icon.set_title(Some(title.as_deref().unwrap_or("")));
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let shortcut = handles
                .global_shortcut
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default();
            let tooltip = tooltip_with_transfers(is_ru, &shortcut, &transfers);
            let _ = handles.app.run_on_main_thread(move || {
                if let Some(h) = TRAY_HANDLES.get() {
                    let _ = h.tray_icon.set_tooltip(Some(tooltip));
                }
            });
        }
    }

    fn copy_recent_item(app: &AppHandle, idx: usize) {
        let Some(handles) = TRAY_HANDLES.get() else {
            return;
        };
        let entry_id = handles
            .recent_ids
            .lock()
            .ok()
            .and_then(|ids| ids.get(idx).cloned());
        let Some(entry_id) = entry_id else {
            return;
        };
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<AppState>();
            if let Err(e) = crate::commands::copy_history_entry_inner(&state, &entry_id).await {
                tracing::warn!("Failed to copy recent item from tray: {}", e);
            }
        });
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn send_picked_files(app: AppHandle, paths: Vec<std::path::PathBuf>) {
        if paths.is_empty() {
            return;
        }
        tauri::async_runtime::spawn(async move {
            let state = crate::sync_core::state();
            if state.device_identity.read().await.is_none() {
                crate::drop_window::hide_drop_window(&app);
                crate::show_main_window(&app);
                return;
            }
            let peers = crate::transfer::online_paired_peers(state).await;
            if peers.is_empty() {
                crate::drop_window::hide_drop_window(&app);
                crate::show_main_window(&app);
                let _ = app.emit("file-send-error", crate::transfer::ERR_NO_ONLINE_DEVICES);
            } else if peers.len() == 1 {
                let target = Some(vec![peers[0].peer_id.clone()]);
                for path in paths {
                    if let Err(e) =
                        crate::transfer::send_path(path.clone(), None, None, false, target.clone())
                            .await
                    {
                        tracing::warn!("Failed to send file {} from tray: {}", path.display(), e);
                    }
                }
            } else {
                let string_paths: Vec<String> = paths
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                crate::emit_pick_file_recipients(&app, string_paths, peers);
            }
        });
    }

    /// Open the native file picker dialog and send selected files to paired peers.
    pub fn open_send_file_dialog(app: &AppHandle) {
        #[cfg(target_os = "macos")]
        {
            let app_for_main = app.clone();
            let _ = app.run_on_main_thread(move || {
                use objc2::MainThreadMarker;
                use objc2_app_kit::{NSApplication, NSModalResponseOK, NSOpenPanel};

                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                #[allow(deprecated)]
                NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
                let panel = NSOpenPanel::openPanel(mtm);
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                panel.setAllowsMultipleSelection(true);
                if panel.runModal() == NSModalResponseOK {
                    let urls = panel.URLs();
                    let count = urls.count();
                    let mut paths = Vec::with_capacity(count);
                    for i in 0..count {
                        let url = urls.objectAtIndex(i);
                        if let Some(p) = url.path() {
                            paths.push(std::path::PathBuf::from(p.to_string()));
                        }
                    }
                    send_picked_files(app_for_main, paths);
                }
            });
        }
        #[cfg(target_os = "windows")]
        {
            let app_for_picker = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Ok(paths) =
                    tokio::task::spawn_blocking(crate::windows_dialogs::pick_files).await
                {
                    send_picked_files(
                        app_for_picker,
                        paths.into_iter().map(std::path::PathBuf::from).collect(),
                    );
                }
            });
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            crate::show_main_window(app);
        }
    }

    /// Setup system tray with menu and click handlers (desktop only)
    pub fn setup_tray(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        let snapshot = tauri::async_runtime::block_on(collect_tray_snapshot(app));
        let (menu, recent_ids, transfer_items, tooltip) = build_tray_menu(app, &snapshot)?;

        #[cfg(target_os = "macos")]
        let tray_bytes: &[u8] = include_bytes!("../icons/tray-icon.png");
        #[cfg(not(target_os = "macos"))]
        let tray_bytes: &[u8] = include_bytes!("../icons/32x32.png");
        let tray_image = tauri::image::Image::from_bytes(tray_bytes)
            .unwrap_or_else(|_| app.default_window_icon().unwrap().clone());

        let tray_icon = TrayIconBuilder::new()
            .icon(tray_image)
            .icon_as_template(cfg!(target_os = "macos"))
            .menu(&menu)
            .show_menu_on_left_click(true)
            .tooltip(tooltip)
            .on_menu_event(move |app, event| {
                let id = event.id.as_ref();
                if id.starts_with("transfer_") {
                    crate::show_main_window(app);
                    return;
                }
                if let Some(idx_str) = id.strip_prefix("recent_") {
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        copy_recent_item(app, idx);
                    }
                    return;
                }

                match id {
                    "show" => {
                        crate::show_main_window(app);
                    }
                    "send_file" => {
                        open_send_file_dialog(app);
                    }
                    "drop_window" => {
                        crate::drop_window::show_manual(app);
                    }
                    "open_files_dir" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();
                            let dir = state.settings.read().await.received_files_dir.clone();
                            if let Some(path) =
                                crate::files::resolve_dir(&dir, || app.path().download_dir().ok())
                            {
                                if let Err(e) = std::fs::create_dir_all(&path) {
                                    tracing::warn!(
                                        "Failed to create received files dir {}: {}",
                                        path.display(),
                                        e
                                    );
                                }
                                if let Err(e) = tauri_plugin_opener::OpenerExt::opener(&app)
                                    .open_path(path.to_string_lossy(), None::<&str>)
                                {
                                    tracing::warn!(
                                        "Failed to open received files dir {}: {}",
                                        path.display(),
                                        e
                                    );
                                }
                            }
                        });
                    }
                    "sync_toggle" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();

                            let new_state = {
                                let mut settings = state.settings.write().await;
                                settings.auto_sync_enabled = !settings.auto_sync_enabled;
                                let new_state = settings.auto_sync_enabled;

                                if let Err(e) = save_settings(&settings) {
                                    tracing::error!("Failed to save settings: {}", e);
                                }

                                new_state
                            };

                            let _ = app.emit(
                                "settings-changed",
                                serde_json::json!({ "auto_sync_enabled": new_state }),
                            );

                            refresh_tray(&app);

                            info!("Clipboard sync toggled to: {}", new_state);
                        });
                    }
                    "update_available" | "open_settings" => {
                        crate::show_main_window(app);
                        let _ = app.emit("navigate", "settings");
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                }
            })
            .build(app)?;

        #[cfg(target_os = "macos")]
        {
            let title = tray_title_for_transfers(&snapshot.active_transfers);
            let _ = tray_icon.set_title(Some(title.as_deref().unwrap_or("")));
        }

        let _ = TRAY_HANDLES.set(TrayHandles {
            app: app.clone(),
            tray_icon,
            recent_ids: Mutex::new(recent_ids),
            transfer_items: Mutex::new(transfer_items),
            is_ru: Mutex::new(resolve_is_ru(&snapshot.language)),
            global_shortcut: Mutex::new(snapshot.global_shortcut.clone()),
        });

        info!("System tray initialized");
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn resolve_is_ru_explicit_languages() {
            assert!(resolve_is_ru("ru"));
            assert!(!resolve_is_ru("en"));
        }

        #[test]
        fn format_shortcut_display_handles_empty_and_default() {
            assert_eq!(format_shortcut_display(""), "");
            assert_eq!(format_shortcut_display("   "), "");
            #[cfg(target_os = "macos")]
            assert_eq!(format_shortcut_display("CommandOrControl+Shift+D"), "⌘⇧D");
            #[cfg(not(target_os = "macos"))]
            assert_eq!(
                format_shortcut_display("CommandOrControl+Shift+D"),
                "Ctrl+Shift+D"
            );
        }

        #[test]
        fn tooltip_label_handles_empty_and_shortcut() {
            assert_eq!(tooltip_label(false, ""), "Clipper");
            assert_eq!(tooltip_label(true, ""), "Clipper");
            #[cfg(target_os = "macos")]
            {
                assert_eq!(
                    tooltip_label(false, "CommandOrControl+Shift+D"),
                    "Clipper — ⌘⇧D to open"
                );
                assert_eq!(
                    tooltip_label(true, "CommandOrControl+Shift+D"),
                    "Clipper — ⌘⇧D чтобы открыть"
                );
            }
        }

        #[test]
        fn format_recent_label_collapses_whitespace_and_truncates() {
            assert_eq!(
                format_recent_label("hello\n  world\t!", None, false),
                "hello world !"
            );
            let long = "а".repeat(50);
            let formatted = format_recent_label(&long, None, true);
            assert_eq!(formatted, format!("{}…", "а".repeat(42)));
            assert_eq!(
                format_recent_label("Image 100×100 · 5 KB", Some("image/png"), false),
                "[Image] Image 100×100 · 5 KB"
            );
            assert_eq!(
                format_recent_label("Image 100×100 · 5 KB", Some("image/png"), true),
                "[Изображение] Image 100×100 · 5 KB"
            );
        }

        #[test]
        fn status_label_formats_counts() {
            assert_eq!(status_label(false, &[]), "No connected devices");
            assert_eq!(status_label(true, &[]), "Нет подключённых устройств");
            assert_eq!(
                status_label(false, &["MacBook".to_string()]),
                "Connected: MacBook"
            );
            assert_eq!(
                status_label(true, &["MacBook".to_string()]),
                "Подключено: MacBook"
            );
            assert_eq!(
                status_label(false, &["A".to_string(), "B".to_string()]),
                "Connected devices: 2"
            );
            assert_eq!(
                status_label(true, &["A".to_string(), "B".to_string()]),
                "Подключено устройств: 2"
            );
        }

        fn make_transfer(
            direction: &str,
            bytes: u64,
            total: u64,
            status: &str,
            name: &str,
        ) -> crate::transfer::TransferProgress {
            crate::transfer::TransferProgress {
                id: "t1".into(),
                name: name.into(),
                device: "MacBook".into(),
                direction: direction.into(),
                bytes,
                total,
                status: status.into(),
            }
        }

        #[test]
        fn tray_title_for_transfers_filters_arrows_and_pct() {
            assert_eq!(tray_title_for_transfers(&[]), None);
            assert_eq!(
                tray_title_for_transfers(&[make_transfer("send", 1024, 1024 * 1024, "active", "a")]),
                None
            );
            assert_eq!(
                tray_title_for_transfers(&[make_transfer(
                    "receive",
                    2 * 1024 * 1024,
                    4 * 1024 * 1024,
                    "active",
                    "a"
                )]),
                Some("↓ 50%".to_string())
            );
            assert_eq!(
                tray_title_for_transfers(&[make_transfer(
                    "send",
                    999,
                    10 * 1024 * 1024,
                    "waiting",
                    "a"
                )]),
                Some("↑ 0%".to_string())
            );
            assert_eq!(
                tray_title_for_transfers(&[
                    make_transfer("send", 2 * 1024 * 1024, 4 * 1024 * 1024, "active", "a"),
                    make_transfer("receive", 2 * 1024 * 1024, 4 * 1024 * 1024, "active", "b"),
                ]),
                Some("⇅ 50%".to_string())
            );
            assert_eq!(
                tray_title_for_transfers(&[make_transfer(
                    "send",
                    4 * 1024 * 1024,
                    4 * 1024 * 1024,
                    "active",
                    "a"
                )]),
                Some("↑ 100%".to_string())
            );
            assert_eq!(
                tray_title_for_transfers(&[make_transfer(
                    "send",
                    4 * 1024 * 1024 - 1,
                    4 * 1024 * 1024,
                    "active",
                    "a"
                )]),
                Some("↑ 99%".to_string())
            );
            assert_eq!(
                tray_title_for_transfers(&[make_transfer(
                    "send",
                    4 * 1024 * 1024,
                    4 * 1024 * 1024,
                    "done",
                    "a"
                )]),
                None
            );
        }

        #[test]
        fn format_transfer_menu_label_formats_active_waiting_and_truncates() {
            let waiting = make_transfer("receive", 0, 10 * 1024 * 1024, "waiting", "archive.tar.gz");
            assert_eq!(
                format_transfer_menu_label(&waiting, false),
                "↓ archive.tar.gz · Waiting…"
            );
            assert_eq!(
                format_transfer_menu_label(&waiting, true),
                "↓ archive.tar.gz · Ожидание…"
            );

            let long_name = "a".repeat(35);
            let active = make_transfer("send", 5 * 1024 * 1024, 10 * 1024 * 1024, "active", &long_name);
            let expected_name = format!("{}…", "a".repeat(28));
            assert_eq!(
                format_transfer_menu_label(&active, false),
                format!("↑ {} · 50% (5.0/10.0 MB)", expected_name)
            );
            assert_eq!(
                format_transfer_menu_label(&active, true),
                format!("↑ {} · 50% (5.0/10.0 МБ)", expected_name)
            );
        }

        #[test]
        fn tooltip_with_transfers_shows_summary_or_shortcut() {
            assert_eq!(
                tooltip_with_transfers(false, "", &[]),
                "Clipper"
            );
            assert_eq!(
                tooltip_with_transfers(
                    false,
                    "",
                    &[make_transfer("receive", 2 * 1024 * 1024, 4 * 1024 * 1024, "active", "big.zip")]
                ),
                "Clipper — ↓ 50%"
            );
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{
    on_transfer_progress, open_send_file_dialog, refresh_tray, refresh_tray_global, setup_tray,
};

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn refresh_tray_global() {}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[allow(dead_code)]
pub fn on_transfer_progress() {}
