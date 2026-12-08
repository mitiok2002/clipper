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
        Self {
            id: Uuid::new_v4().to_string(),
            content: content.history_text(),
            content_hash: content.hash(),
            timestamp,
            origin_device_id: device_id.to_string(),
            origin_device_name: device_name.to_string(),
            is_local,
            content_type: content.wire_content_type(),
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
