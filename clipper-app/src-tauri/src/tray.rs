//! System tray support (desktop only)
//!
//! This module provides system tray functionality for desktop platforms.
//! On mobile platforms (Android/iOS), all functions are no-ops.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop {
    use std::sync::{Mutex, OnceLock};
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

        TraySnapshot {
            language,
            sync_enabled,
            global_shortcut,
            connected_peer_names,
            vault_unlocked,
            recent_entries,
        }
    }

    fn build_tray_menu(
        app: &AppHandle,
        snapshot: &TraySnapshot,
    ) -> tauri::Result<(Menu<Wry>, Vec<String>, String)> {
        let is_ru = resolve_is_ru(&snapshot.language);
        let shortcut = snapshot.global_shortcut.trim();
        let accel = (!shortcut.is_empty()).then_some(shortcut);

        let show_item = match MenuItem::with_id(app, "show", show_label(is_ru), true, accel) {
            Ok(item) => item,
            Err(_) => MenuItem::with_id(app, "show", show_label(is_ru), true, None::<&str>)?,
        };
        let send_file_item =
            MenuItem::with_id(app, "send_file", send_file_label(is_ru), true, None::<&str>)?;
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
        let settings_item =
            MenuItem::with_id(app, "open_settings", settings_label(is_ru), true, None::<&str>)?;
        let quit_item = MenuItem::with_id(app, "quit", quit_label(is_ru), true, None::<&str>)?;

        let menu = Menu::with_items(
            app,
            &[
                &show_item,
                &send_file_item,
                &open_files_item,
                &sep1,
                &status_item,
                &sync_item,
                &sep2,
                &recent_submenu,
                &sep3,
                &settings_item,
                &quit_item,
            ],
        )?;

        let tooltip = tooltip_label(is_ru, shortcut);
        Ok((menu, recent_ids, tooltip))
    }

    fn apply_tray_snapshot(app: &AppHandle, snapshot: &TraySnapshot) {
        let Some(handles) = TRAY_HANDLES.get() else {
            return;
        };
        match build_tray_menu(app, snapshot) {
            Ok((menu, recent_ids, tooltip)) => {
                if let Ok(mut guard) = handles.recent_ids.lock() {
                    *guard = recent_ids;
                }
                if let Err(e) = handles.tray_icon.set_menu(Some(menu)) {
                    tracing::warn!("Failed to update tray menu: {}", e);
                }
                if let Err(e) = handles.tray_icon.set_tooltip(Some(tooltip)) {
                    tracing::warn!("Failed to update tray tooltip: {}", e);
                }
            }
            Err(e) => {
                tracing::warn!("Failed to build tray menu: {}", e);
            }
        }
    }

    fn refresh_tray(app: &tauri::AppHandle) {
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
            let entry = {
                let history = state.clipboard_history.read().await;
                history.iter().find(|e| e.id == entry_id).cloned()
            };
            let Some(entry) = entry else {
                return;
            };
            let content = match entry.content_type {
                None => crate::clipboard::ClipContent::Text(entry.content),
                Some(_) => match state.cached_image(&entry.content_hash).await {
                    Some(img) => img,
                    None => {
                        tracing::warn!("Cached image no longer available to copy from tray");
                        return;
                    }
                },
            };
            let hash = content.hash();
            if let Some(monitor) = state.clipboard_monitor.read().await.as_ref().cloned() {
                monitor.set_last_hash(hash).await;
            }
            if let Err(e) = crate::clipboard::monitor::set_clipboard(&content) {
                tracing::warn!("Failed to copy recent item from tray: {}", e);
            }
        });
    }

    /// Setup system tray with menu and click handlers (desktop only)
    pub fn setup_tray(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        let snapshot = tauri::async_runtime::block_on(collect_tray_snapshot(app));
        let (menu, recent_ids, tooltip) = build_tray_menu(app, &snapshot)?;

        let tray_image = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon.png"))
            .unwrap_or_else(|_| app.default_window_icon().unwrap().clone());

        let tray_icon = TrayIconBuilder::new()
            .icon(tray_image)
            .icon_as_template(cfg!(target_os = "macos"))
            .menu(&menu)
            .show_menu_on_left_click(true)
            .tooltip(tooltip)
            .on_menu_event(move |app, event| {
                let id = event.id.as_ref();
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
                        #[cfg(target_os = "macos")]
                        {
                            let _ = app.run_on_main_thread(|| {
                                use objc2::MainThreadMarker;
                                use objc2_app_kit::{NSApplication, NSModalResponseOK, NSOpenPanel};

                                let Some(mtm) = MainThreadMarker::new() else {
                                    return;
                                };
                                #[allow(deprecated)]
                                NSApplication::sharedApplication(mtm)
                                    .activateIgnoringOtherApps(true);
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
                                    if !paths.is_empty() {
                                        tauri::async_runtime::spawn(async move {
                                            for path in paths {
                                                if let Err(e) = crate::transfer::send_path(
                                                    path.clone(),
                                                    None,
                                                    None,
                                                    false,
                                                )
                                                .await
                                                {
                                                    tracing::warn!(
                                                        "Failed to send file {} from tray: {}",
                                                        path.display(),
                                                        e
                                                    );
                                                }
                                            }
                                        });
                                    }
                                }
                            });
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            crate::show_main_window(app);
                        }
                    }
                    "open_files_dir" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = app.state::<AppState>();
                            let dir = state.settings.read().await.received_files_dir.clone();
                            if let Some(path) =
                                crate::files::resolve_dir(&dir, || app.path().desktop_dir().ok())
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
                    "open_settings" => {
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

        let _ = TRAY_HANDLES.set(TrayHandles {
            app: app.clone(),
            tray_icon,
            recent_ids: Mutex::new(recent_ids),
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
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{refresh_tray_global, setup_tray};

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn refresh_tray_global() {}
