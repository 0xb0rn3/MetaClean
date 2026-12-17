use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Photo,
    Video,
    Audio,
    AnimatedImage,
    RawPhoto,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaState {
    New,
    NeedsReview,
    HasMetadata,
    ReadyToClean,
    CleanedByMetaClean,
    Unsupported,
    PermissionLost,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub media_store_id: String,
    pub content_uri: String,
    pub display_name: String,
    pub mime_type: Option<String>,
    pub extension: Option<String>,
    pub relative_path: Option<String>,
    pub size_bytes: u64,
    pub modified_epoch_seconds: i64,
    pub generation_added: Option<i64>,
    pub generation_modified: Option<i64>,
    pub kind: MediaKind,
    pub state: MediaState,
}

impl MediaItem {
    pub fn has_stable_media_identity(&self) -> bool {
        !self.media_store_id.is_empty() && self.content_uri.starts_with("content://")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaStoreCursor {
    pub volume_name: String,
    pub store_version: String,
    pub last_generation: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_pathless_or_non_content_identity() {
        let item = MediaItem {
            media_store_id: "12".into(),
            content_uri: "/sdcard/DCIM/a.jpg".into(),
            display_name: "a.jpg".into(),
            mime_type: Some("image/jpeg".into()),
            extension: Some("jpg".into()),
            relative_path: Some("DCIM/Camera/".into()),
            size_bytes: 42,
            modified_epoch_seconds: 0,
            generation_added: None,
            generation_modified: None,
            kind: MediaKind::Photo,
            state: MediaState::New,
        };
        assert!(!item.has_stable_media_identity());
    }
}
