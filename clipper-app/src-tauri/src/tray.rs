//! System tray support (desktop only)
//!
//! This module provides system tray functionality for desktop platforms.
//! On mobile platforms (Android/iOS), all functions are no-ops.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop {
    use std::sync::OnceLock;
    use tauri::{
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
        Emitter, Manager, Wry,
    };
    use tracing::info;

    use crate::state::AppState;
    use crate::storage::save_settings;

    struct TrayHandles {
        show_item: MenuItem<Wry>,
        sync_item: MenuItem<Wry>,
        quit_item: MenuItem<Wry>,
        tray_icon: TrayIcon<Wry>,
    }

    static TRAY_HANDLES: OnceLock<TrayHandles> = OnceLock::new();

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

    fn sync_label(is_ru: bool, sync_enabled: bool) -> &'static str {
        match (is_ru, sync_enabled) {
            (true, true) => "Автосинхронизация: Вкл",
            (true, false) => "Автосинхронизация: Выкл",
            (false, true) => "Auto Sync: On",
            (false, false) => "Auto Sync: Off",
        }
    }

    fn quit_label(is_ru: bool) -> &'static str {
        if is_ru {
            "Выход"
        } else {
            "Quit"
        }
    }

    fn tooltip_label(is_ru: bool) -> &'static str {
        if cfg!(target_os = "macos") {
            if is_ru {
                "Clipper — ⌘⇧D чтобы открыть"
            } else {
                "Clipper — ⌘⇧D to open"
            }
        } else if is_ru {
            "Clipper — Ctrl+Shift+D чтобы открыть"
        } else {
            "Clipper — Ctrl+Shift+D to open"
        }
    }

    pub fn refresh_tray_labels(language: &str, sync_enabled: bool) {
        let Some(handles) = TRAY_HANDLES.get() else {
            return;
        };
        let is_ru = resolve_is_ru(language);
        let _ = handles.show_item.set_text(show_label(is_ru));
        let _ = handles.sync_item.set_text(sync_label(is_ru, sync_enabled));
        let _ = handles.quit_item.set_text(quit_label(is_ru));
        let _ = handles.tray_icon.set_tooltip(Some(tooltip_label(is_ru)));
    }

    /// Setup system tray with menu and click handlers (desktop only)
    pub fn setup_tray(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        // Get initial sync state and language
        let state = app.state::<AppState>();
        let (sync_enabled, language) = tauri::async_runtime::block_on(async {
            let settings = state.settings.read().await;
            (settings.auto_sync_enabled, settings.language.clone())
        });
        let is_ru = resolve_is_ru(&language);

        // Create menu items
        let show_item = MenuItem::with_id(
            app,
            "show",
            show_label(is_ru),
            true,
            Some("CommandOrControl+Shift+D"),
        )?;
        let sync_item = MenuItem::with_id(
            app,
            "sync_toggle",
            sync_label(is_ru, sync_enabled),
            true,
            None::<&str>,
        )?;
        let quit_item = MenuItem::with_id(app, "quit", quit_label(is_ru), true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&show_item, &sync_item, &quit_item])?;

        // Build tray with icon from app resources
        let tray_icon = TrayIconBuilder::new()
            .icon(app.default_window_icon().unwrap().clone())
            .menu(&menu)
            .show_menu_on_left_click(false)
            .tooltip(tooltip_label(is_ru))
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    // Toggle window visibility on the left click
                    if let Some(window) = tray.app_handle().get_webview_window("main") {
                        if window.is_visible().unwrap_or(false) {
                            let _ = window.hide();
                        } else {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                }
            })
            .on_menu_event(move |app, event| match event.id.as_ref() {
                "show" => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                "sync_toggle" => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<AppState>();

                        // Toggle sync setting
                        let (new_state, language) = {
                            let mut settings = state.settings.write().await;
                            settings.auto_sync_enabled = !settings.auto_sync_enabled;
                            let new_state = settings.auto_sync_enabled;
                            let language = settings.language.clone();

                            // Save settings to disk
                            if let Err(e) = save_settings(&settings) {
                                tracing::error!("Failed to save settings: {}", e);
                            }

                            (new_state, language)
                        };

                        // Emit event to frontend to update UI
                        let _ = app.emit(
                            "settings-changed",
                            serde_json::json!({ "auto_sync_enabled": new_state }),
                        );

                        // Update the tray labels
                        refresh_tray_labels(&language, new_state);

                        info!("Clipboard sync toggled to: {}", new_state);
                    });
                }
                "quit" => {
                    app.exit(0);
                }
                _ => {}
            })
            .build(app)?;

        let _ = TRAY_HANDLES.set(TrayHandles {
            show_item,
            sync_item,
            quit_item,
            tray_icon,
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
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{refresh_tray_labels, setup_tray};

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn refresh_tray_labels(_language: &str, _sync_enabled: bool) {}
