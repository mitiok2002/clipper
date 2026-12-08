use crate::security::hash_bytes;

/// Largest image we sync, in bytes (encoded PNG/JPEG). A full-screen Retina
/// screenshot is typically 1-6 MB.
pub const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

pub const MIME_TEXT: &str = "text/plain";
pub const MIME_PNG: &str = "image/png";
pub const MIME_JPEG: &str = "image/jpeg";

/// What is on the clipboard: text or an encoded image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipContent {
    /// Empty text means "the clipboard was cleared".
    Text(String),
    Image(ImageData),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageData {
    /// MIME_PNG or MIME_JPEG
    pub mime: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl ImageData {
    /// Builds image data from encoded PNG/JPEG bytes, or None if the format is unknown.
    pub fn from_encoded(bytes: Vec<u8>) -> Option<Self> {
        let (mime, (width, height)) = if let Some(size) = png_size(&bytes) {
            (MIME_PNG, size)
        } else if let Some(size) = jpeg_size(&bytes) {
            (MIME_JPEG, size)
        } else {
            return None;
        };
        Some(Self {
            mime: mime.to_string(),
            bytes,
            width,
            height,
        })
    }
}

impl ClipContent {
    pub fn is_clear(&self) -> bool {
        matches!(self, ClipContent::Text(t) if t.is_empty())
    }

    /// SHA-256 of the wire bytes. For text this equals the original text hash,
    /// so hashes stay compatible with history and peers from before images.
    pub fn hash(&self) -> String {
        hash_bytes(&self.wire_bytes())
    }

    pub fn wire_bytes(&self) -> Vec<u8> {
        match self {
            ClipContent::Text(t) => t.as_bytes().to_vec(),
            ClipContent::Image(img) => img.bytes.clone(),
        }
    }

    /// None for text (the field is omitted on the wire for compatibility).
    pub fn wire_content_type(&self) -> Option<String> {
        match self {
            ClipContent::Text(_) => None,
            ClipContent::Image(img) => Some(img.mime.clone()),
        }
    }

    pub fn from_wire(content_type: Option<&str>, bytes: Vec<u8>) -> Option<Self> {
        match content_type {
            None | Some(MIME_TEXT) => String::from_utf8(bytes).ok().map(ClipContent::Text),
            Some(MIME_PNG) | Some(MIME_JPEG) => ImageData::from_encoded(bytes).map(ClipContent::Image),
            Some(_) => None,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            ClipContent::Text(t) => t.len(),
            ClipContent::Image(img) => img.bytes.len(),
        }
    }

    /// Text stored in history for this content: the text itself, or a short
    /// description for images (image bytes are not kept in the vault).
    pub fn history_text(&self) -> String {
        match self {
            ClipContent::Text(t) => t.clone(),
            ClipContent::Image(img) => format!(
                "Image {}×{} · {}",
                img.width,
                img.height,
                human_size(img.bytes.len())
            ),
        }
    }
}

fn human_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", (bytes + 1023) / 1024)
    }
}

fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if b.len() < 24 || b[..8] != SIG || &b[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    Some((w, h))
}

fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        // SOF0..SOF15 except DHT (C4), JPG (C8), DAC (CC)
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_png() -> Vec<u8> {
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&1920u32.to_be_bytes());
        b.extend_from_slice(&1080u32.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    #[test]
    fn text_hash_is_unchanged() {
        let t = ClipContent::Text("hello".into());
        assert_eq!(t.hash(), crate::security::hash_content("hello"));
    }

    #[test]
    fn png_roundtrip_over_wire() {
        let img = ImageData::from_encoded(tiny_png()).unwrap();
        assert_eq!((img.width, img.height), (1920, 1080));
        let c = ClipContent::Image(img);
        let back = ClipContent::from_wire(c.wire_content_type().as_deref(), c.wire_bytes()).unwrap();
        assert_eq!(back, c);
        assert!(c.history_text().starts_with("Image 1920×1080"));
    }

    #[test]
    fn jpeg_size_is_parsed() {
        // SOI, APP0 (len 4), SOF0 with height 600, width 800
        let b = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02,
            0x58, 0x03, 0x20, 0x03, 0x01, 0x22, 0x00,
        ];
        assert_eq!(jpeg_size(&b), Some((800, 600)));
    }

    #[test]
    fn unknown_type_is_rejected() {
        assert!(ClipContent::from_wire(Some("application/zip"), vec![1, 2, 3]).is_none());
        assert!(ClipContent::from_wire(Some(MIME_PNG), vec![1, 2, 3]).is_none());
    }
}
