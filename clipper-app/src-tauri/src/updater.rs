//! Cross-platform in-app update checking and installation.
//!
//! - Desktop (macOS / Windows / Linux): delegates to `tauri-plugin-updater`,
//!   which verifies minisign signatures against the embedded public key.
//! - Android: fetches `latest.json` and downloads/verifies/installs the APK via
//!   `ClipperSyncService` (`UpdateInstaller.kt`) over the Android bridge.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const UPDATE_MANIFEST_URL: &str =
    "https://github.com/mitiok2002/clipper/releases/latest/download/latest.json";
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const ALLOWED_APK_PREFIX: &str =
    "https://github.com/mitiok2002/clipper/releases/download/";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressPayload {
    pub phase: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallUpdateResult {
    pub started: bool,
    pub needs_install_permission: bool,
    pub message: Option<String>,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidPendingUpdate {
    pub version: String,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
    pub url: String,
    pub sha256: String,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[derive(Debug, Deserialize)]
struct LatestManifest {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    android: Option<std::collections::HashMap<String, AndroidAbiEntry>>,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[derive(Debug, Deserialize)]
struct AndroidAbiEntry {
    url: String,
    sha256: String,
}

static AVAILABLE_VERSION: LazyLock<std::sync::Mutex<Option<String>>> =
    LazyLock::new(|| std::sync::Mutex::new(None));

static INSTALL_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

#[cfg_attr(not(desktop), allow(dead_code))]
pub fn available_version() -> Option<String> {
    AVAILABLE_VERSION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn set_available_version(version: Option<String>) {
    *AVAILABLE_VERSION.lock().unwrap_or_else(|e| e.into_inner()) = version;
}

struct InstallInProgressGuard;

impl InstallInProgressGuard {
    fn acquire() -> std::result::Result<Self, String> {
        if INSTALL_IN_PROGRESS
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("An update installation is already in progress".to_string());
        }
        Ok(Self)
    }
}

impl Drop for InstallInProgressGuard {
    fn drop(&mut self) {
        INSTALL_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

/// Parses the `major.minor.patch` core of a version string, stripping an optional
/// leading `v` and any `-prerelease` / `+build` suffixes.
#[allow(dead_code)]
pub fn parse_semver(v: &str) -> Option<(u64, u64, u64)> {
    parse_semver_parts(v).map(|(core, _)| core)
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn parse_semver_parts(v: &str) -> Option<((u64, u64, u64), Option<String>)> {
    let trimmed = v.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let without_build = without_v
        .split_once('+')
        .map(|(before, _)| before)
        .unwrap_or(without_v);
    let (core_str, pre) = match without_build.split_once('-') {
        Some((core, pre)) if !pre.is_empty() => (core, Some(pre.to_string())),
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut parts = core_str.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(((major, minor, patch), pre))
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn compare_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;

    let mut a_parts = a.split('.');
    let mut b_parts = b.split('.');
    loop {
        match (a_parts.next(), b_parts.next()) {
            (None, None) => return Equal,
            (None, Some(_)) => return Less,
            (Some(_), None) => return Greater,
            (Some(ap), Some(bp)) => {
                let ord = match (parse_numeric_part(ap), parse_numeric_part(bp)) {
                    (Some(an), Some(bn)) => an.cmp(&bn),
                    (Some(_), None) => Less,
                    (None, Some(_)) => Greater,
                    (None, None) => ap.cmp(bp),
                };
                if ord != Equal {
                    return ord;
                }
            }
        }
    }
}

/// Returns true if `candidate` is strictly newer than `current` according to SemVer
/// (core `major.minor.patch`, with stable release > pre-release for identical cores).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let Some((curr_core, curr_pre)) = parse_semver_parts(current) else {
        return false;
    };
    let Some((cand_core, cand_pre)) = parse_semver_parts(candidate) else {
        return false;
    };

    if cand_core != curr_core {
        return cand_core > curr_core;
    }

    match (curr_pre.as_deref(), cand_pre.as_deref()) {
        (Some(_), None) => true,
        (None, Some(_)) | (None, None) => false,
        (Some(curr), Some(cand)) => compare_prerelease(cand, curr).is_gt(),
    }
}

/// Parses a `latest.json` manifest body for Android (`arm64-v8a`), validating
/// version freshness, HTTPS download URL prefix, and SHA-256 hex digest.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn parse_android_manifest(
    body: &str,
    current_version: &str,
) -> std::result::Result<Option<AndroidPendingUpdate>, String> {
    let manifest: LatestManifest =
        serde_json::from_str(body).map_err(|e| format!("Invalid update manifest JSON: {e}"))?;

    if !is_newer_version(current_version, &manifest.version) {
        return Ok(None);
    }

    let Some(android_map) = manifest.android else {
        return Ok(None);
    };
    let Some(entry) = android_map.get("arm64-v8a") else {
        return Ok(None);
    };

    let url = entry.url.trim().to_string();
    if !url.starts_with(ALLOWED_APK_PREFIX) {
        return Err(format!("Untrusted APK download URL: {url}"));
    }

    let sha256_trimmed = entry.sha256.trim();
    if sha256_trimmed.len() != 64 || !sha256_trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid APK SHA-256 checksum in manifest".to_string());
    }

    let normalized_version = manifest
        .version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();

    Ok(Some(AndroidPendingUpdate {
        version: normalized_version,
        notes: manifest.notes,
        pub_date: manifest.pub_date,
        url,
        sha256: sha256_trimmed.to_ascii_lowercase(),
    }))
}

#[cfg(desktop)]
mod platform {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, LazyLock, Mutex};
    use std::time::{Duration, Instant};

    use tauri::{AppHandle, Emitter};
    use tauri_plugin_updater::{Update, UpdaterExt};

    use super::*;

    static PENDING_UPDATE: LazyLock<tokio::sync::Mutex<Option<Update>>> =
        LazyLock::new(|| tokio::sync::Mutex::new(None));

    pub async fn check_for_update(
        app: &AppHandle,
    ) -> std::result::Result<Option<UpdateInfo>, String> {
        let updater = app
            .updater()
            .map_err(|e| format!("Failed to initialize updater: {e}"))?;
        let maybe_update = updater
            .check()
            .await
            .map_err(|e| format!("Failed to check for updates: {e}"))?;

        match maybe_update {
            Some(update) => {
                let version = update
                    .version
                    .trim()
                    .trim_start_matches(['v', 'V'])
                    .to_string();
                let info = UpdateInfo {
                    version: version.clone(),
                    notes: update.body.clone(),
                    pub_date: update.date.map(|d| d.to_string()),
                };
                *PENDING_UPDATE.lock().await = Some(update);
                set_available_version(Some(version));
                crate::tray::refresh_tray(app);
                Ok(Some(info))
            }
            None => {
                *PENDING_UPDATE.lock().await = None;
                set_available_version(None);
                crate::tray::refresh_tray(app);
                Ok(None)
            }
        }
    }

    pub async fn install_update(
        app: &AppHandle,
    ) -> std::result::Result<InstallUpdateResult, String> {
        let _guard = InstallInProgressGuard::acquire()?;
        let update = { PENDING_UPDATE.lock().await.take() }.ok_or_else(|| {
            "No pending update available. Check for updates first.".to_string()
        })?;

        let downloaded = Arc::new(AtomicU64::new(0));
        let total_seen = Arc::new(Mutex::new(Option::<u64>::None));
        let last_emit = Arc::new(Mutex::new(Option::<Instant>::None));

        let app_chunk = app.clone();
        let downloaded_chunk = Arc::clone(&downloaded);
        let total_chunk = Arc::clone(&total_seen);
        let last_emit_chunk = Arc::clone(&last_emit);

        let app_finish = app.clone();
        let downloaded_finish = Arc::clone(&downloaded);
        let total_finish = Arc::clone(&total_seen);

        let result = update
            .download_and_install(
                move |chunk_len, content_length| {
                    let current =
                        downloaded_chunk.fetch_add(chunk_len as u64, Ordering::Relaxed)
                            + chunk_len as u64;
                    if let Ok(mut guard) = total_chunk.lock() {
                        if content_length.is_some() {
                            *guard = content_length;
                        }
                    }
                    let total_bytes = total_chunk.lock().ok().and_then(|g| *g).or(content_length);

                    let now = Instant::now();
                    let is_complete = total_bytes.is_some_and(|t| current >= t);
                    let should_emit = match last_emit_chunk.lock() {
                        Ok(mut guard) => match *guard {
                            Some(prev)
                                if !is_complete
                                    && now.duration_since(prev) < Duration::from_millis(100) =>
                            {
                                false
                            }
                            _ => {
                                *guard = Some(now);
                                true
                            }
                        },
                        Err(_) => true,
                    };

                    if should_emit {
                        let _ = app_chunk.emit(
                            "update-progress",
                            UpdateProgressPayload {
                                phase: "downloading".to_string(),
                                downloaded_bytes: current,
                                total_bytes,
                            },
                        );
                    }
                },
                move || {
                    let current = downloaded_finish.load(Ordering::Relaxed);
                    let total_bytes = total_finish.lock().ok().and_then(|g| *g);
                    let _ = app_finish.emit(
                        "update-progress",
                        UpdateProgressPayload {
                            phase: "installing".to_string(),
                            downloaded_bytes: current,
                            total_bytes,
                        },
                    );
                },
            )
            .await;

        if let Err(e) = result {
            *PENDING_UPDATE.lock().await = Some(update);
            return Err(format!("Failed to install update: {e}"));
        }

        set_available_version(None);
        crate::tray::refresh_tray(app);

        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            app_clone.restart();
        });

        Ok(InstallUpdateResult {
            started: true,
            needs_install_permission: false,
            message: None,
        })
    }
}

#[cfg(target_os = "android")]
mod platform {
    use std::sync::LazyLock;

    use tauri::AppHandle;

    use super::*;

    static PENDING_ANDROID_UPDATE: LazyLock<tokio::sync::Mutex<Option<AndroidPendingUpdate>>> =
        LazyLock::new(|| tokio::sync::Mutex::new(None));

    pub async fn check_for_update(
        _app: &AppHandle,
    ) -> std::result::Result<Option<UpdateInfo>, String> {
        let body = crate::android_bridge::fetch_update_manifest(UPDATE_MANIFEST_URL).await?;
        let parsed = parse_android_manifest(&body, env!("CARGO_PKG_VERSION"))?;

        match parsed {
            Some(pending) => {
                let info = UpdateInfo {
                    version: pending.version.clone(),
                    notes: pending.notes.clone(),
                    pub_date: pending.pub_date.clone(),
                };
                let ver = pending.version.clone();
                *PENDING_ANDROID_UPDATE.lock().await = Some(pending);
                set_available_version(Some(ver));
                Ok(Some(info))
            }
            None => {
                *PENDING_ANDROID_UPDATE.lock().await = None;
                set_available_version(None);
                Ok(None)
            }
        }
    }

    pub async fn install_update(
        app: &AppHandle,
    ) -> std::result::Result<InstallUpdateResult, String> {
        let _guard = InstallInProgressGuard::acquire()?;
        let pending = { PENDING_ANDROID_UPDATE.lock().await.clone() }.ok_or_else(|| {
            "No pending update available. Check for updates first.".to_string()
        })?;

        crate::android_bridge::install_android_update(
            app,
            &pending.url,
            &pending.sha256,
            &pending.version,
        )
        .await
    }
}

#[cfg(target_os = "ios")]
mod platform {
    use tauri::AppHandle;

    use super::*;

    pub async fn check_for_update(
        _app: &AppHandle,
    ) -> std::result::Result<Option<UpdateInfo>, String> {
        Ok(None)
    }

    pub async fn install_update(
        _app: &AppHandle,
    ) -> std::result::Result<InstallUpdateResult, String> {
        Err("In-app updates are not supported on iOS".to_string())
    }
}

pub use platform::{check_for_update, install_update};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semver_handles_variants_and_rejects_invalid() {
        assert_eq!(parse_semver("0.9.1"), Some((0, 9, 1)));
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("V2.0.10-rc.1+build.5"), Some((2, 0, 10)));
        assert_eq!(parse_semver(" 1.0.0 "), Some((1, 0, 0)));
        assert_eq!(parse_semver("1.2"), None);
        assert_eq!(parse_semver("1.2.3.4"), None);
        assert_eq!(parse_semver("1.2.a"), None);
        assert_eq!(parse_semver("1.2.3-"), None);
    }

    #[test]
    fn is_newer_version_compares_core_and_prerelease() {
        assert!(is_newer_version("0.9.1", "0.9.2"));
        assert!(is_newer_version("0.9.1", "v0.10.0"));
        assert!(is_newer_version("v0.9.1", "1.0.0"));
        assert!(!is_newer_version("0.9.2", "0.9.2"));
        assert!(!is_newer_version("0.9.2", "v0.9.1"));
        assert!(!is_newer_version("1.0.0", "0.9.9"));

        // Pre-release vs stable release with same core
        assert!(is_newer_version("1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer_version("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer_version("1.0.0-rc.1", "1.0.0-rc.2"));
        assert!(is_newer_version("1.0.0-alpha.2", "1.0.0-alpha.10"));
        assert!(!is_newer_version("1.0.0-rc.2", "1.0.0-rc.1"));

        // Invalid inputs never trigger update
        assert!(!is_newer_version("0.9.1", "not-a-version"));
        assert!(!is_newer_version("bad", "0.9.2"));
    }

    fn valid_sha256_upper() -> String {
        "A".repeat(64)
    }

    #[test]
    fn parse_android_manifest_accepts_valid_newer_release() {
        let sha = valid_sha256_upper();
        let body = format!(
            r#"{{
                "version": "v0.9.2",
                "notes": "Bug fixes",
                "pub_date": "2026-12-11T00:00:00Z",
                "android": {{
                    "arm64-v8a": {{
                        "url": "https://github.com/mitiok2002/clipper/releases/download/v0.9.2/Clipper-0.9.2-arm64.apk",
                        "sha256": "{sha}"
                    }}
                }}
            }}"#
        );

        let parsed = parse_android_manifest(&body, "0.9.1")
            .expect("valid manifest should parse")
            .expect("newer version should return Some");
        assert_eq!(parsed.version, "0.9.2");
        assert_eq!(parsed.notes.as_deref(), Some("Bug fixes"));
        assert_eq!(parsed.pub_date.as_deref(), Some("2026-12-11T00:00:00Z"));
        assert_eq!(
            parsed.url,
            "https://github.com/mitiok2002/clipper/releases/download/v0.9.2/Clipper-0.9.2-arm64.apk"
        );
        assert_eq!(parsed.sha256, "a".repeat(64));
    }

    #[test]
    fn parse_android_manifest_returns_none_when_up_to_date_or_missing_arm64() {
        let sha = valid_sha256_upper();
        let same_version = format!(
            r#"{{
                "version": "0.9.1",
                "android": {{
                    "arm64-v8a": {{
                        "url": "https://github.com/mitiok2002/clipper/releases/download/v0.9.1/app.apk",
                        "sha256": "{sha}"
                    }}
                }}
            }}"#
        );
        assert_eq!(parse_android_manifest(&same_version, "0.9.1"), Ok(None));

        let no_android = r#"{"version": "0.9.2", "notes": "Desktop only"}"#;
        assert_eq!(parse_android_manifest(no_android, "0.9.1"), Ok(None));

        let wrong_abi = format!(
            r#"{{
                "version": "0.9.2",
                "android": {{
                    "armeabi-v7a": {{
                        "url": "https://github.com/mitiok2002/clipper/releases/download/v0.9.2/app.apk",
                        "sha256": "{sha}"
                    }}
                }}
            }}"#
        );
        assert_eq!(parse_android_manifest(&wrong_abi, "0.9.1"), Ok(None));
    }

    #[test]
    fn parse_android_manifest_rejects_untrusted_url_and_bad_sha256() {
        let sha = valid_sha256_upper();
        let untrusted_url = format!(
            r#"{{
                "version": "0.9.2",
                "android": {{
                    "arm64-v8a": {{
                        "url": "https://evil.example.com/app.apk",
                        "sha256": "{sha}"
                    }}
                }}
            }}"#
        );
        assert!(parse_android_manifest(&untrusted_url, "0.9.1").is_err());

        let short_sha = r#"{
            "version": "0.9.2",
            "android": {
                "arm64-v8a": {
                    "url": "https://github.com/mitiok2002/clipper/releases/download/v0.9.2/app.apk",
                    "sha256": "deadbeef"
                }
            }
        }"#;
        assert!(parse_android_manifest(short_sha, "0.9.1").is_err());

        let non_hex_sha = format!(
            r#"{{
                "version": "0.9.2",
                "android": {{
                    "arm64-v8a": {{
                        "url": "https://github.com/mitiok2002/clipper/releases/download/v0.9.2/app.apk",
                        "sha256": "{}"
                    }}
                }}
            }}"#,
            "z".repeat(64)
        );
        assert!(parse_android_manifest(&non_hex_sha, "0.9.1").is_err());
        assert!(parse_android_manifest("not json", "0.9.1").is_err());
    }
}
