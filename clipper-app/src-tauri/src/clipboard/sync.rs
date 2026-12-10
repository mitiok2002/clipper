use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::security::hash_content;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardEntry {
    pub id: String,
    pub content: String,
    pub content_hash: String,
    pub timestamp: DateTime<Utc>,
    pub origin_device_id: String,
    pub origin_device_name: String,
    pub is_local: bool,
    /// MIME type for non-text entries (images). For images `content` holds a
    /// short description; the bytes live only in memory (see AppState::image_cache).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Small JPEG data URL thumbnail (~3-8 KB) for image history previews.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
}

impl ClipboardEntry {
    pub fn new_local(content: String, device_id: &str, device_name: &str) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            content_hash: hash_content(&content),
            content,
            timestamp: Utc::now(),
            origin_device_id: device_id.to_string(),
            origin_device_name: device_name.to_string(),
            is_local: true,
            content_type: None,
            thumbnail: None,
        }
    }

    pub fn new_remote(
        content: String,
        content_hash: String,
        timestamp: DateTime<Utc>,
        device_id: &str,
        device_name: &str,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            content,
            content_hash,
            timestamp,
            origin_device_id: device_id.to_string(),
            origin_device_name: device_name.to_string(),
            is_local: false,
            content_type: None,
            thumbnail: None,
        }
    }

    /// History entry for any clipboard content; `content_hash` is the content's wire hash.
    pub fn for_content(
        content: &super::ClipContent,
        timestamp: DateTime<Utc>,
        device_id: &str,
        device_name: &str,
        is_local: bool,
    ) -> Self {
        let thumbnail = match content {
            super::ClipContent::Text(_) => None,
            super::ClipContent::Image(img) => super::compress::make_thumbnail(img),
        };
        Self {
            id: Uuid::new_v4().to_string(),
            content: content.history_text(),
            content_hash: content.hash(),
            timestamp,
            origin_device_id: device_id.to_string(),
            origin_device_name: device_name.to_string(),
            is_local,
            content_type: content.wire_content_type(),
            thumbnail,
        }
    }

    pub fn preview(&self, max_length: usize) -> String {
        if self.content.len() <= max_length {
            self.content.clone()
        } else {
            format!("{}...", &self.content[..max_length])
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

    use super::*;
    use crate::clipboard::content::ImageData;
    use crate::clipboard::ClipContent;

    #[test]
    fn clipboard_entry_deserializes_without_thumbnail_field() {
        let json = r#"{
            "id": "entry-1",
            "content": "hello",
            "content_hash": "abc",
            "timestamp": "2026-01-01T00:00:00Z",
            "origin_device_id": "dev-1",
            "origin_device_name": "Mac",
            "is_local": true
        }"#;
        let entry: ClipboardEntry = serde_json::from_str(json).unwrap();
        assert_eq!(entry.id, "entry-1");
        assert!(entry.thumbnail.is_none());
    }

    #[test]
    fn clipboard_entry_for_image_generates_thumbnail() {
        let img = RgbaImage::from_fn(320, 180, |x, y| {
            Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255])
        });
        let mut bytes = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        let image_data = ImageData::from_encoded(bytes).unwrap();
        let content = ClipContent::Image(image_data);
        let entry = ClipboardEntry::for_content(&content, Utc::now(), "dev-1", "Mac", true);
        let thumb = entry.thumbnail.as_deref().unwrap();
        assert!(thumb.starts_with("data:image/jpeg;base64,"));
    }
}
