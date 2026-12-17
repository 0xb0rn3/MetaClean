use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanReceiptIndex {
    pub schema_version: u32,
    pub entries: Vec<CleanReceiptEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanReceiptEntry {
    pub media_store_id: String,
    pub original_display_name: String,
    pub output_sha256: String,
    pub output_size_bytes: u64,
    pub engine_version: String,
    pub cleaned_at_epoch_seconds: i64,
    pub removed_metadata_groups: Vec<String>,
    pub content_credentials_removed: bool,
}

impl Default for CleanReceiptIndex {
    fn default() -> Self { Self { schema_version: 1, entries: Vec::new() } }
}

impl CleanReceiptIndex {
    /// A name alone never marks an item as clean. Its current content hash
    /// and MediaStore identity must match the saved local receipt.
    pub fn recognizes(&self, media_store_id: &str, sha256: &str) -> bool {
        self.entries.iter().any(|entry| {
            entry.media_store_id == media_store_id && entry.output_sha256.eq_ignore_ascii_case(sha256)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_recognizes_only_the_same_item_and_content_hash() {
        let mut index = CleanReceiptIndex::default();
        index.entries.push(CleanReceiptEntry {
            media_store_id: "42".into(),
            original_display_name: "image.jpg".into(),
            output_sha256: "abcd".into(),
            output_size_bytes: 120,
            engine_version: "0.1.0".into(),
            cleaned_at_epoch_seconds: 1,
            removed_metadata_groups: vec!["EXIF".into(), "XMP".into()],
            content_credentials_removed: false,
        });
        assert!(index.recognizes("42", "ABCD"));
        assert!(!index.recognizes("43", "ABCD"));
        assert!(!index.recognizes("42", "ffff"));
    }
}
