use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::peers::get_data_dir;
use crate::clipboard::compress::ImageCompression;
use crate::error::Result;

/// Screen lock mode protecting the app UI while sync continues in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenLockMode {
    #[default]
    Off,
    Pin,
    Biometric,
}

/// Where newly captured Android screenshots should be delivered on paired devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotTarget {
    /// Send new screenshots straight to paired devices' clipboard.
    #[default]
    Clipboard,
    /// Save new screenshots as files in the paired devices' received-files folder.
    File,
    /// Send to clipboard and also save as a file.
    Both,
}

/// Screen edge where the floating file drop window docks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DropWindowPosition {
    Left,
    #[default]
    Edge,
    Right,
}

/// Application settings stored in settings.json.
///
/// Note: This struct uses `#[serde(default)]` for backward compatibility.
/// Old settings files missing new fields will use defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub device_name: String,
    pub auto_sync_enabled: bool,
    pub clipboard_history_limit: usize,
    /// Whether to persist clipboard history across app restarts.
    /// When true, history is saved to the encrypted vault.
    /// When false, history is cleared on exit.
    pub keep_history: bool,
    /// Whether to persist full-resolution clipboard history images on disk in
    /// encrypted form (`history_images/`), bounded by `clipboard_history_limit`.
    /// Only takes effect when `keep_history` is also enabled.
    pub keep_history_images: bool,
    pub clipboard_poll_interval_ms: u64,
    /// Preferred authentication method for vault access.
    /// Currently only "pin" is supported. None means not yet configured (onboarding).
    pub auth_method: Option<String>,
    /// Whether to hide clipboard content in the UI (privacy mode).
    /// When true, content is masked with dots.
    pub hide_clipboard_content: bool,
    /// Lock the window after this many minutes without use. 0 means never.
    /// Only the window is locked: sync keeps running.
    pub auto_lock_minutes: u32,
    /// Keep the vault key in the OS keychain / Android Keystore so the app
    /// unlocks itself at launch and syncs without a PIN.
    pub remember_unlock: bool,
    /// Desktop: start at login was turned on once by default.
    pub autostart_initialized: bool,
    /// Send a copy only after it has stayed on the clipboard this long, so
    /// temporary rewrites (paste as plain text, snippets) are not synced.
    pub clipboard_settle_ms: u64,
    /// Skip content marked concealed/transient by other apps (password managers).
    pub skip_sensitive_content: bool,
    /// When the clipboard is cleared here, clear it on paired devices too.
    pub sync_clipboard_clear: bool,
    /// Sync images (screenshots, copied pictures), not just text.
    pub sync_images: bool,
    /// How much to shrink images before sending them.
    pub image_compression: ImageCompression,
    /// Android: send each new screenshot to paired devices as a file.
    pub send_new_screenshots: bool,
    /// Android: the MediaStore folder (relative path) watched for new screenshots.
    pub screenshots_folder: String,
    /// Android: where to deliver newly captured screenshots on paired devices.
    pub screenshot_target: ScreenshotTarget,
    /// Save files that paired devices send (shared files, screenshots).
    pub accept_files: bool,
    /// Where received files are saved. Desktop: a folder path, empty means
    /// Downloads. Android: a folder inside Download, empty means "Clipper".
    pub received_files_dir: String,
    /// App identifiers whose copies are never synced (macOS bundle IDs / Windows exe names).
    pub ignored_apps: Vec<String>,
    /// UI language preference: "system", "en", or "ru".
    pub language: String,
    /// UI theme preference: "system", "light", or "dark".
    pub theme: String,
    /// Global shortcut to toggle the window (empty disables it).
    pub global_shortcut: String,
    /// App screen lock mode (PIN or biometric) on top of an open vault.
    pub screen_lock_mode: ScreenLockMode,
    /// Argon2id hash of the screen lock PIN ("salt_hex:hash_hex"). Never serialized to frontend.
    #[serde(skip_serializing)]
    pub screen_lock_pin_hash: Option<String>,
    /// Show the floating drop zone window when dragging files (or open it manually from tray).
    pub drop_window_enabled: bool,
    /// Screen edge where the floating drop zone window appears.
    pub drop_window_position: DropWindowPosition,
    /// When true, restrict networking to LAN only (disable iroh relay & public discovery).
    pub lan_only: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            device_name: get_default_device_name(),
            auto_sync_enabled: true,
            clipboard_history_limit: 50,
            keep_history: true,
            keep_history_images: false,
            clipboard_poll_interval_ms: 500,
            auth_method: None,
            hide_clipboard_content: false,
            auto_lock_minutes: 0,
            remember_unlock: true,
            autostart_initialized: false,
            clipboard_settle_ms: 1000,
            skip_sensitive_content: true,
            sync_clipboard_clear: true,
            sync_images: true,
            image_compression: ImageCompression::default(),
            send_new_screenshots: false,
            screenshots_folder: "Pictures/Screenshots/".to_string(),
            screenshot_target: ScreenshotTarget::Clipboard,
            accept_files: true,
            received_files_dir: String::new(),
            ignored_apps: default_ignored_apps(),
            language: "system".to_string(),
            theme: "system".to_string(),
            global_shortcut: "CommandOrControl+Shift+D".to_string(),
            screen_lock_mode: ScreenLockMode::Off,
            screen_lock_pin_hash: None,
            drop_window_enabled: true,
            drop_window_position: DropWindowPosition::Edge,
            lan_only: false,
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn default_ignored_apps() -> Vec<String> {
    [
        "com.1password.1password",
        "com.agilebits.onepassword7",
        "com.bitwarden.desktop",
        "com.apple.keychainaccess",
        "com.apple.Passwords",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[cfg(target_os = "windows")]
fn default_ignored_apps() -> Vec<String> {
    [
        "1password.exe",
        "bitwarden.exe",
        "keepass.exe",
        "keepassxc.exe",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn get_default_device_name() -> String {
    hostname::get()
        .map(|h| h.to_string_lossy().to_string())
        .unwrap_or_else(|_| "Unknown Device".to_string())
}

fn get_settings_path() -> Result<PathBuf> {
    let data_dir = get_data_dir()?;
    Ok(data_dir.join("settings.json"))
}

pub fn load_settings() -> Result<AppSettings> {
    let path = get_settings_path()?;

    if !path.exists() {
        return Ok(AppSettings::default());
    }

    let content = std::fs::read_to_string(&path)?;
    let settings: AppSettings = serde_json::from_str(&content)?;
    Ok(settings)
}

fn serialize_settings_for_disk(settings: &AppSettings) -> Result<String> {
    let mut value = serde_json::to_value(settings)?;
    if let (Some(map), Some(ref hash)) = (value.as_object_mut(), &settings.screen_lock_pin_hash) {
        map.insert(
            "screen_lock_pin_hash".to_string(),
            serde_json::Value::String(hash.clone()),
        );
    }
    Ok(serde_json::to_string_pretty(&value)?)
}

pub fn save_settings(settings: &AppSettings) -> Result<()> {
    let path = get_settings_path()?;
    let content = serialize_settings_for_disk(settings)?;
    std::fs::write(&path, content)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_language_is_system() {
        let settings = AppSettings::default();
        assert_eq!(settings.language, "system");
    }

    #[test]
    fn deserialize_without_language_defaults_to_system() {
        let json = r#"{"device_name":"TestDevice","auto_sync_enabled":false}"#;
        let settings: AppSettings = serde_json::from_str(json).expect("deserialize old settings");
        assert_eq!(settings.device_name, "TestDevice");
        assert!(!settings.auto_sync_enabled);
        assert_eq!(settings.language, "system");
    }

    #[test]
    fn deserialize_explicit_language() {
        let json = r#"{"language":"ru"}"#;
        let settings: AppSettings = serde_json::from_str(json).expect("deserialize settings with language");
        assert_eq!(settings.language, "ru");
    }

    #[test]
    fn default_theme_is_system() {
        let settings = AppSettings::default();
        assert_eq!(settings.theme, "system");
    }

    #[test]
    fn deserialize_without_theme_defaults_to_system() {
        let json = r#"{"device_name":"TestDevice","auto_sync_enabled":false}"#;
        let settings: AppSettings = serde_json::from_str(json).expect("deserialize old settings");
        assert_eq!(settings.device_name, "TestDevice");
        assert!(!settings.auto_sync_enabled);
        assert_eq!(settings.theme, "system");
    }

    #[test]
    fn deserialize_explicit_theme() {
        let light: AppSettings =
            serde_json::from_str(r#"{"theme":"light"}"#).expect("deserialize settings with light theme");
        assert_eq!(light.theme, "light");

        let dark: AppSettings =
            serde_json::from_str(r#"{"theme":"dark"}"#).expect("deserialize settings with dark theme");
        assert_eq!(dark.theme, "dark");
    }

    #[test]
    fn default_screenshot_target_is_clipboard() {
        let settings = AppSettings::default();
        assert_eq!(settings.screenshot_target, ScreenshotTarget::Clipboard);
    }

    #[test]
    fn deserialize_without_screenshot_target_defaults_to_clipboard() {
        let json = r#"{"device_name":"TestDevice","send_new_screenshots":true}"#;
        let settings: AppSettings = serde_json::from_str(json).expect("deserialize old settings");
        assert_eq!(settings.screenshot_target, ScreenshotTarget::Clipboard);
    }

    #[test]
    fn deserialize_explicit_screenshot_targets() {
        let clipboard: AppSettings =
            serde_json::from_str(r#"{"screenshot_target":"clipboard"}"#).expect("deserialize clipboard");
        assert_eq!(clipboard.screenshot_target, ScreenshotTarget::Clipboard);

        let file: AppSettings = serde_json::from_str(r#"{"screenshot_target":"file"}"#).expect("deserialize file");
        assert_eq!(file.screenshot_target, ScreenshotTarget::File);

        let both: AppSettings = serde_json::from_str(r#"{"screenshot_target":"both"}"#).expect("deserialize both");
        assert_eq!(both.screenshot_target, ScreenshotTarget::Both);
    }

    #[test]
    fn default_global_shortcut_is_cmd_shift_d() {
        let settings = AppSettings::default();
        assert_eq!(settings.global_shortcut, "CommandOrControl+Shift+D");
    }

    #[test]
    fn deserialize_without_global_shortcut_defaults_to_cmd_shift_d() {
        let json = r#"{"device_name":"TestDevice","auto_sync_enabled":true}"#;
        let settings: AppSettings = serde_json::from_str(json).expect("deserialize old settings");
        assert_eq!(settings.global_shortcut, "CommandOrControl+Shift+D");
    }

    #[test]
    fn deserialize_explicit_and_empty_global_shortcut() {
        let custom: AppSettings =
            serde_json::from_str(r#"{"global_shortcut":"CommandOrControl+Shift+C"}"#)
                .expect("deserialize custom global_shortcut");
        assert_eq!(custom.global_shortcut, "CommandOrControl+Shift+C");

        let empty: AppSettings =
            serde_json::from_str(r#"{"global_shortcut":""}"#)
                .expect("deserialize empty global_shortcut");
        assert_eq!(empty.global_shortcut, "");
    }

    #[test]
    fn default_screen_lock_is_off_and_none() {
        let settings = AppSettings::default();
        assert_eq!(settings.screen_lock_mode, ScreenLockMode::Off);
        assert_eq!(settings.screen_lock_pin_hash, None);
    }

    #[test]
    fn deserialize_without_screen_lock_defaults_to_off() {
        let json = r#"{"device_name":"TestDevice","auto_sync_enabled":true}"#;
        let settings: AppSettings = serde_json::from_str(json).expect("deserialize old settings");
        assert_eq!(settings.screen_lock_mode, ScreenLockMode::Off);
        assert_eq!(settings.screen_lock_pin_hash, None);
    }

    #[test]
    fn deserialize_explicit_screen_lock_modes_and_skip_serializing_hash() {
        let pin: AppSettings = serde_json::from_str(
            r#"{"screen_lock_mode":"pin","screen_lock_pin_hash":"abcd:1234"}"#,
        )
        .expect("deserialize pin screen lock");
        assert_eq!(pin.screen_lock_mode, ScreenLockMode::Pin);
        assert_eq!(pin.screen_lock_pin_hash.as_deref(), Some("abcd:1234"));

        let serialized = serde_json::to_string(&pin).expect("serialize settings for frontend");
        assert!(!serialized.contains("screen_lock_pin_hash"));
        assert!(!serialized.contains("abcd:1234"));
        assert!(serialized.contains(r#""screen_lock_mode":"pin""#));

        let bio: AppSettings =
            serde_json::from_str(r#"{"screen_lock_mode":"biometric"}"#).expect("deserialize biometric");
        assert_eq!(bio.screen_lock_mode, ScreenLockMode::Biometric);
        assert_eq!(bio.screen_lock_pin_hash, None);

        let on_disk = serialize_settings_for_disk(&pin).expect("serialize settings for disk");
        let reloaded: AppSettings = serde_json::from_str(&on_disk).expect("reload disk settings");
        assert_eq!(reloaded.screen_lock_mode, ScreenLockMode::Pin);
        assert_eq!(reloaded.screen_lock_pin_hash.as_deref(), Some("abcd:1234"));
    }

    #[test]
    fn default_keep_history_images_is_false_and_backward_compatible() {
        let settings = AppSettings::default();
        assert!(!settings.keep_history_images);

        let old_json = r#"{"device_name":"TestDevice","keep_history":true}"#;
        let parsed: AppSettings = serde_json::from_str(old_json).expect("deserialize old settings");
        assert!(!parsed.keep_history_images);

        let enabled: AppSettings =
            serde_json::from_str(r#"{"keep_history_images":true}"#).expect("deserialize enabled");
        assert!(enabled.keep_history_images);
    }

    #[test]
    fn default_drop_window_settings_and_backward_compatible() {
        let settings = AppSettings::default();
        assert!(settings.drop_window_enabled);
        assert_eq!(settings.drop_window_position, DropWindowPosition::Edge);

        let old_json = r#"{"device_name":"TestDevice","auto_sync_enabled":true}"#;
        let parsed: AppSettings = serde_json::from_str(old_json).expect("deserialize old settings");
        assert!(parsed.drop_window_enabled);
        assert_eq!(parsed.drop_window_position, DropWindowPosition::Edge);

        let disabled_left: AppSettings = serde_json::from_str(
            r#"{"drop_window_enabled":false,"drop_window_position":"left"}"#,
        )
        .expect("deserialize left drop window");
        assert!(!disabled_left.drop_window_enabled);
        assert_eq!(disabled_left.drop_window_position, DropWindowPosition::Left);

        let edge: AppSettings =
            serde_json::from_str(r#"{"drop_window_position":"edge"}"#).expect("deserialize edge");
        assert_eq!(edge.drop_window_position, DropWindowPosition::Edge);

        let right: AppSettings =
            serde_json::from_str(r#"{"drop_window_position":"right"}"#).expect("deserialize right");
        assert_eq!(right.drop_window_position, DropWindowPosition::Right);
    }

    #[test]
    fn default_lan_only_is_false_and_backward_compatible() {
        let settings = AppSettings::default();
        assert!(!settings.lan_only);

        let old_json = r#"{"device_name":"TestDevice","auto_sync_enabled":true}"#;
        let parsed: AppSettings = serde_json::from_str(old_json).expect("deserialize old settings");
        assert!(!parsed.lan_only);

        let enabled: AppSettings =
            serde_json::from_str(r#"{"lan_only":true}"#).expect("deserialize lan_only true");
        assert!(enabled.lan_only);
    }
}
