use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tokio::sync::{mpsc, RwLock};
use tracing::{debug, warn};

use super::content::{ClipContent, MAX_IMAGE_BYTES};
use crate::storage::AppSettings;

/// Hash recorded after the clipboard was cleared, so an empty clipboard is not
/// reported again until something new has been copied.
pub const CLEARED_HASH: &str = "__cleared__";

#[derive(Debug, Clone)]
pub struct ClipboardChange {
    /// Empty text means "the clipboard was cleared" (see `is_clear`).
    pub content: ClipContent,
    pub content_hash: String,
    pub is_local: bool,
}

impl ClipboardChange {
    pub fn local(content: ClipContent) -> Self {
        Self {
            content_hash: content.hash(),
            content,
            is_local: true,
        }
    }

    pub fn is_clear(&self) -> bool {
        self.content.is_clear()
    }
}

/// What the monitor saw on one poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Snapshot {
    /// Text or an image that may be synced, with the app that was frontmost when it was read.
    Content {
        content: ClipContent,
        source_app: Option<String>,
    },
    /// Content other apps asked clipboard tools not to record
    /// (passwords, temporary pastes, generated content).
    Marked { content: Option<ClipContent> },
    /// The clipboard holds nothing at all (it was cleared).
    Empty,
    /// Content we do not sync (files, unsupported formats) or a read failure.
    Other,
}

/// Decision for the content currently on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    Send { content: ClipContent, hash: String },
    SendClear,
    /// Remember this hash without sending, so it is never sent later.
    Suppress { hash: String },
}

/// Pure decision logic, kept apart from clipboard I/O so it can be unit-tested.
#[derive(Debug, Default)]
pub(crate) struct Debouncer {
    pending: Option<(String, Instant)>,
}

impl Debouncer {
    pub fn decide(
        &mut self,
        snapshot: Snapshot,
        last_hash: Option<&str>,
        settings: &FilterSettings,
        now: Instant,
    ) -> Action {
        match snapshot {
            Snapshot::Other => {
                self.pending = None;
                Action::None
            }
            Snapshot::Empty => {
                self.pending = None;
                match last_hash {
                    Some(h) if h != CLEARED_HASH && settings.sync_clear => Action::SendClear,
                    _ => Action::None,
                }
            }
            Snapshot::Marked { content } => {
                self.pending = None;
                match content {
                    Some(c) if !c.is_clear() && settings.skip_marked => {
                        let hash = c.hash();
                        if last_hash == Some(hash.as_str()) {
                            Action::None
                        } else {
                            Action::Suppress { hash }
                        }
                    }
                    Some(c) if !c.is_clear() => self.decide(
                        Snapshot::Content {
                            content: c,
                            source_app: None,
                        },
                        last_hash,
                        settings,
                        now,
                    ),
                    _ => Action::None,
                }
            }
            Snapshot::Content {
                content,
                source_app,
            } => {
                if !settings.allows(&content) {
                    self.pending = None;
                    return Action::None;
                }
                let hash = content.hash();
                if last_hash == Some(hash.as_str()) {
                    // Back to what we already know: a temporary rewrite was undone.
                    self.pending = None;
                    return Action::None;
                }
                if let Some(app) = source_app.as_deref() {
                    if settings
                        .ignored_apps
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(app))
                    {
                        self.pending = None;
                        return Action::Suppress { hash };
                    }
                }
                match &self.pending {
                    Some((h, since)) if *h == hash => {
                        if now.duration_since(*since) >= settings.settle {
                            self.pending = None;
                            Action::Send { content, hash }
                        } else {
                            Action::None
                        }
                    }
                    _ => {
                        if settings.settle.is_zero() {
                            return Action::Send { content, hash };
                        }
                        self.pending = Some((hash, now));
                        Action::None
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FilterSettings {
    pub settle: Duration,
    pub skip_marked: bool,
    pub sync_clear: bool,
    pub sync_images: bool,
    pub ignored_apps: Vec<String>,
    pub max_text_bytes: usize,
    pub max_image_bytes: usize,
}

impl FilterSettings {
    fn from_settings(s: &AppSettings) -> Self {
        Self {
            settle: Duration::from_millis(s.clipboard_settle_ms),
            skip_marked: s.skip_sensitive_content,
            sync_clear: s.sync_clipboard_clear,
            sync_images: s.sync_images,
            ignored_apps: s.ignored_apps.clone(),
            max_text_bytes: crate::network::MAX_CLIPBOARD_CONTENT_BYTES,
            max_image_bytes: MAX_IMAGE_BYTES,
        }
    }

    fn allows(&self, content: &ClipContent) -> bool {
        match content {
            ClipContent::Text(t) => !t.is_empty() && t.len() <= self.max_text_bytes,
            ClipContent::Image(img) => {
                if !self.sync_images {
                    return false;
                }
                if img.bytes.len() > self.max_image_bytes {
                    debug!("Image too large to sync: {} bytes", img.bytes.len());
                    return false;
                }
                true
            }
        }
    }
}

pub struct ClipboardMonitor {
    last_hash: Arc<RwLock<Option<String>>>,
    poll_interval: Duration,
    running: Arc<RwLock<bool>>,
}

impl ClipboardMonitor {
    pub fn new(poll_interval_ms: u64) -> Self {
        Self {
            last_hash: Arc::new(RwLock::new(None)),
            poll_interval: Duration::from_millis(poll_interval_ms),
            running: Arc::new(RwLock::new(false)),
        }
    }

    pub async fn start(
        &self,
        settings: Arc<RwLock<AppSettings>>,
        tx: mpsc::Sender<ClipboardChange>,
    ) {
        {
            let mut running = self.running.write().await;
            if *running {
                warn!("Clipboard monitor already running");
                return;
            }
            *running = true;
        }

        debug!(
            "Starting clipboard monitor with {:?} poll interval",
            self.poll_interval
        );

        let last_hash = self.last_hash.clone();
        let poll_interval = self.poll_interval;
        let running = self.running.clone();

        tokio::spawn(async move {
            let mut debouncer = Debouncer::default();
            loop {
                if !*running.read().await {
                    debug!("Clipboard monitor stopping");
                    break;
                }

                // On Android/iOS a background app cannot read the clipboard; outgoing
                // content arrives through the share sheet or the native Android service.
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                {
                    let filter = FilterSettings::from_settings(&*settings.read().await);
                    let snapshot = read_snapshot();
                    let mut last = last_hash.write().await;
                    let action =
                        debouncer.decide(snapshot, last.as_deref(), &filter, Instant::now());
                    let change = match action {
                        Action::None => None,
                        Action::Suppress { hash } => {
                            debug!("Clipboard change not synced (marked or ignored app)");
                            *last = Some(hash);
                            None
                        }
                        Action::Send { content, hash } => {
                            debug!("Clipboard content changed, hash: {}", &hash[..8]);
                            *last = Some(hash.clone());
                            Some(ClipboardChange {
                                content,
                                content_hash: hash,
                                is_local: true,
                            })
                        }
                        Action::SendClear => {
                            debug!("Clipboard cleared");
                            *last = Some(CLEARED_HASH.to_string());
                            Some(ClipboardChange::local(ClipContent::Text(String::new())))
                        }
                    };
                    drop(last);
                    if let Some(change) = change {
                        if tx.send(change).await.is_err() {
                            tracing::error!("Failed to send clipboard change - receiver dropped");
                            break;
                        }
                    }
                }

                #[cfg(any(target_os = "android", target_os = "ios"))]
                {
                    let _ = (&settings, &last_hash, &tx, &mut debouncer);
                }

                tokio::time::sleep(poll_interval).await;
            }

            *running.write().await = false;
        });
    }

    #[allow(dead_code)]
    pub async fn stop(&self) {
        let mut running = self.running.write().await;
        *running = false;
    }

    /// Set the last known hash to prevent the monitor from treating
    /// received clipboard content as a local change (echo prevention).
    pub async fn set_last_hash(&self, hash: String) {
        let mut last = self.last_hash.write().await;
        *last = Some(hash);
    }

    #[allow(dead_code)]
    pub async fn get_last_hash(&self) -> Option<String> {
        let last = self.last_hash.read().await;
        last.clone()
    }
}

#[cfg(target_os = "macos")]
fn read_snapshot() -> Snapshot {
    crate::clipboard::macos::read_snapshot()
}

#[cfg(target_os = "windows")]
fn read_snapshot() -> Snapshot {
    crate::clipboard::windows::read_snapshot()
}

#[cfg(all(
    not(target_os = "macos"),
    not(target_os = "windows"),
    not(any(target_os = "android", target_os = "ios"))
))]
fn read_snapshot() -> Snapshot {
    let Some(app) = crate::sync_core::app() else {
        return Snapshot::Other;
    };
    match app.clipboard().read_text() {
        Ok(text) if !text.is_empty() => Snapshot::Content {
            content: ClipContent::Text(text),
            source_app: None,
        },
        _ => Snapshot::Other,
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn rgba_to_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};

    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(rgba, width, height, ExtendedColorType::Rgba8)
        .ok()?;
    Some(out)
}

#[cfg(any(target_os = "windows", test))]
fn maybe_normalize_dibv5(dib: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if dib.len() >= 124 {
        let header_size = u32::from_le_bytes(dib[0..4].try_into().unwrap()) as usize;
        let bit_count = u16::from_le_bytes(dib[14..16].try_into().unwrap());
        let compression = u32::from_le_bytes(dib[16..20].try_into().unwrap());
        let r_mask = u32::from_le_bytes(dib[40..44].try_into().unwrap());
        let g_mask = u32::from_le_bytes(dib[44..48].try_into().unwrap());
        let b_mask = u32::from_le_bytes(dib[48..52].try_into().unwrap());
        let a_mask = u32::from_le_bytes(dib[52..56].try_into().unwrap());

        // Chromium/Electron apps emit 32-bit BI_RGB DIBV5 headers with an alpha mask
        // and no extra 12-byte bitmask block after the header. Converting to a 56-byte
        // BITMAPV3HEADER avoids image::codecs::bmp skipping 12 pixel bytes on V5 BI_BITFIELDS.
        if header_size >= 124
            && header_size <= dib.len()
            && bit_count == 32
            && compression == 0
            && a_mask == 0xff00_0000
        {
            let mut out = Vec::with_capacity(56 + (dib.len() - header_size));
            out.extend_from_slice(&dib[..56]);
            out[0..4].copy_from_slice(&56u32.to_le_bytes()); // BITMAPV3HEADER
            out[16..20].copy_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
            if r_mask == 0 && g_mask == 0 && b_mask == 0 {
                out[40..44].copy_from_slice(&0x00ff_0000u32.to_le_bytes());
                out[44..48].copy_from_slice(&0x0000_ff00u32.to_le_bytes());
                out[48..52].copy_from_slice(&0x0000_00ffu32.to_le_bytes());
            }
            out.extend_from_slice(&dib[header_size..]);
            return std::borrow::Cow::Owned(out);
        }
    }
    std::borrow::Cow::Borrowed(dib)
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    use image::codecs::bmp::BmpDecoder;

    let normalized = maybe_normalize_dibv5(dib);
    let decoder = BmpDecoder::new_without_file_header(std::io::Cursor::new(&*normalized)).ok()?;
    let rgba = image::DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
    rgba_to_png(rgba.as_raw(), rgba.width(), rgba.height())
}

/// Puts received content on this device's clipboard.
pub fn set_clipboard(content: &ClipContent) -> Result<(), String> {
    match content {
        ClipContent::Text(t) => set_clipboard_content(t),
        #[cfg(target_os = "macos")]
        ClipContent::Image(img) => crate::clipboard::macos::write_image(img),
        #[cfg(target_os = "windows")]
        ClipContent::Image(img) => crate::clipboard::windows::write_image(img),
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        ClipContent::Image(_) => Err("Images are not supported on this platform yet".into()),
    }
}

/// The window's clipboard plugin; on Android the sync service writes instead.
fn app() -> Result<&'static tauri::AppHandle, String> {
    crate::sync_core::app().ok_or_else(|| "The app window is not running".to_string())
}

pub fn set_clipboard_content(content: &str) -> Result<(), String> {
    app()?
        .clipboard()
        .write_text(content)
        .map_err(|e| e.to_string())
}

pub fn clear_clipboard_content() -> Result<(), String> {
    app()?.clipboard().clear().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::content::ImageData;

    fn settings() -> FilterSettings {
        FilterSettings {
            settle: Duration::from_millis(1000),
            skip_marked: true,
            sync_clear: true,
            sync_images: true,
            ignored_apps: vec!["com.1password.1password".into()],
            max_text_bytes: 1024,
            max_image_bytes: 64,
        }
    }

    fn text(t: &str, app: Option<&str>) -> Snapshot {
        Snapshot::Content {
            content: ClipContent::Text(t.into()),
            source_app: app.map(Into::into),
        }
    }

    fn image(len: usize) -> Snapshot {
        Snapshot::Content {
            content: ClipContent::Image(ImageData {
                mime: "image/png".into(),
                bytes: vec![7; len],
                width: 1,
                height: 1,
            }),
            source_app: None,
        }
    }

    #[test]
    fn sends_only_after_content_settles() {
        let mut d = Debouncer::default();
        let s = settings();
        let t0 = Instant::now();
        assert_eq!(d.decide(text("hello", None), None, &s, t0), Action::None);
        assert_eq!(
            d.decide(text("hello", None), None, &s, t0 + Duration::from_millis(500)),
            Action::None
        );
        assert!(matches!(
            d.decide(text("hello", None), None, &s, t0 + Duration::from_millis(1000)),
            Action::Send { .. }
        ));
    }

    #[test]
    fn temporary_rewrite_that_is_restored_is_not_sent() {
        let mut d = Debouncer::default();
        let s = settings();
        let orig = crate::security::hash_content("original");
        let t0 = Instant::now();
        assert_eq!(
            d.decide(text("plain paste", None), Some(&orig), &s, t0),
            Action::None
        );
        let restored = t0 + Duration::from_millis(500);
        assert_eq!(
            d.decide(text("original", None), Some(&orig), &s, restored),
            Action::None
        );
        let later = t0 + Duration::from_millis(2000);
        assert_eq!(
            d.decide(text("original", None), Some(&orig), &s, later),
            Action::None
        );
    }

    #[test]
    fn marked_content_is_suppressed() {
        let mut d = Debouncer::default();
        let s = settings();
        let action = d.decide(
            Snapshot::Marked {
                content: Some(ClipContent::Text("secret".into())),
            },
            None,
            &s,
            Instant::now(),
        );
        assert!(matches!(action, Action::Suppress { .. }));
    }

    #[test]
    fn ignored_app_is_suppressed() {
        let mut d = Debouncer::default();
        let s = settings();
        let action = d.decide(
            text("pw", Some("com.1Password.1password")),
            None,
            &s,
            Instant::now(),
        );
        assert!(matches!(action, Action::Suppress { .. }));
    }

    #[test]
    fn clear_is_sent_once_and_not_at_startup() {
        let mut d = Debouncer::default();
        let s = settings();
        let now = Instant::now();
        assert_eq!(d.decide(Snapshot::Empty, None, &s, now), Action::None);
        assert_eq!(
            d.decide(Snapshot::Empty, Some("abc"), &s, now),
            Action::SendClear
        );
        assert_eq!(
            d.decide(Snapshot::Empty, Some(CLEARED_HASH), &s, now),
            Action::None
        );
    }

    #[test]
    fn clear_respects_setting() {
        let mut d = Debouncer::default();
        let mut s = settings();
        s.sync_clear = false;
        assert_eq!(
            d.decide(Snapshot::Empty, Some("abc"), &s, Instant::now()),
            Action::None
        );
    }

    #[test]
    fn image_is_sent_after_settling() {
        let mut d = Debouncer::default();
        let s = settings();
        let t0 = Instant::now();
        assert_eq!(d.decide(image(10), None, &s, t0), Action::None);
        assert!(matches!(
            d.decide(image(10), None, &s, t0 + Duration::from_millis(1000)),
            Action::Send {
                content: ClipContent::Image(_),
                ..
            }
        ));
    }

    #[test]
    fn oversized_or_disabled_images_are_skipped() {
        let mut d = Debouncer::default();
        let mut s = settings();
        let t0 = Instant::now();
        let later = t0 + Duration::from_millis(2000);
        d.decide(image(100), None, &s, t0);
        assert_eq!(d.decide(image(100), None, &s, later), Action::None);
        s.sync_images = false;
        d.decide(image(10), None, &s, t0);
        assert_eq!(d.decide(image(10), None, &s, later), Action::None);
    }

    #[test]
    fn rgba_to_png_roundtrips_with_image_data() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128];
        let png = rgba_to_png(&rgba, 2, 2).expect("PNG encoding should succeed");
        let parsed = super::super::content::ImageData::from_encoded(png)
            .expect("ImageData should parse encoded PNG");
        assert_eq!(parsed.width, 2);
        assert_eq!(parsed.height, 2);
        assert_eq!(parsed.mime, super::super::content::MIME_PNG);
    }

    #[test]
    fn dib_to_png_decodes_24bit_dib_without_file_header() {
        let mut dib = vec![0u8; 40 + 16];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
        dib[4..8].copy_from_slice(&2i32.to_le_bytes()); // biWidth
        dib[8..12].copy_from_slice(&2i32.to_le_bytes()); // biHeight
        dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib[14..16].copy_from_slice(&24u16.to_le_bytes()); // biBitCount
        dib[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib[20..24].copy_from_slice(&16u32.to_le_bytes()); // biSizeImage
        // Row 0 (bottom): blue, green + 2 bytes padding
        dib[40..46].copy_from_slice(&[255, 0, 0, 0, 255, 0]);
        // Row 1 (top): red, white + 2 bytes padding
        dib[48..54].copy_from_slice(&[0, 0, 255, 255, 255, 255]);

        let png = dib_to_png(&dib).expect("DIB should decode to PNG");
        let parsed = super::super::content::ImageData::from_encoded(png)
            .expect("ImageData should parse decoded PNG");
        assert_eq!(parsed.width, 2);
        assert_eq!(parsed.height, 2);
        assert_eq!(parsed.mime, super::super::content::MIME_PNG);
    }

    #[test]
    fn dib_to_png_preserves_alpha_for_32bit_dibv5_bi_rgb() {
        let mut dib = vec![0u8; 124 + 4];
        dib[0..4].copy_from_slice(&124u32.to_le_bytes()); // bV5Size
        dib[4..8].copy_from_slice(&1i32.to_le_bytes()); // bV5Width
        dib[8..12].copy_from_slice(&1i32.to_le_bytes()); // bV5Height
        dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // bV5Planes
        dib[14..16].copy_from_slice(&32u16.to_le_bytes()); // bV5BitCount
        dib[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib[20..24].copy_from_slice(&4u32.to_le_bytes()); // bV5SizeImage
        dib[52..56].copy_from_slice(&0xff00_0000u32.to_le_bytes()); // bV5AlphaMask
        dib[56..60].copy_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB
        dib[124..128].copy_from_slice(&[0x11, 0x22, 0x33, 0x80]); // BGRA

        let png = dib_to_png(&dib).expect("DIBV5 should decode to PNG");
        let decoded = image::load_from_memory(&png)
            .expect("PNG should decode")
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (1, 1));
        assert_eq!(decoded.get_pixel(0, 0).0, [0x33, 0x22, 0x11, 0x80]);
    }
}
