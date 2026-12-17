use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HashedMedia {
    pub media_store_id: String,
    pub display_name: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub sha256: String,
    pub size_bytes: u64,
    pub media: Vec<HashedMedia>,
    pub reclaimable_bytes: u64,
}

/// Exact duplicate grouping. Content hash and size both have to match; filenames
/// and paths are deliberately irrelevant. Single-member groups are omitted.
pub fn exact_groups(media: impl IntoIterator<Item = HashedMedia>) -> Vec<DuplicateGroup> {
    let mut groups: HashMap<(u64, String), Vec<HashedMedia>> = HashMap::new();

    for item in media {
        if item.sha256.len() != 64 || !item.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        groups.entry((item.size_bytes, item.sha256.to_ascii_lowercase()))
            .or_default()
            .push(item);
    }

    let mut result: Vec<_> = groups.into_iter()
        .filter_map(|((size_bytes, sha256), mut members)| {
            if members.len() < 2 {
                return None;
            }
            members.sort_by(|a, b| {
                a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())
                    .then_with(|| a.media_store_id.cmp(&b.media_store_id))
            });
            let copies = u64::try_from(members.len().saturating_sub(1)).unwrap_or(u64::MAX);
            let reclaimable_bytes = size_bytes.saturating_mul(copies);
            Some(DuplicateGroup { sha256, size_bytes, media: members, reclaimable_bytes })
        })
        .collect();

    result.sort_by(|a, b| b.reclaimable_bytes.cmp(&a.reclaimable_bytes)
        .then_with(|| a.sha256.cmp(&b.sha256)));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, name: &str, hash: &str, size: u64) -> HashedMedia {
        HashedMedia {
            media_store_id: id.into(),
            display_name: name.into(),
            size_bytes: size,
            sha256: hash.into(),
        }
    }

    #[test]
    fn finds_byte_identical_media_even_when_names_differ() {
        let hash = "a".repeat(64);
        let groups = exact_groups([
            item("1", "IMG_001.jpg", &hash, 100),
            item("2", "Telegram Image.jpg", &hash.to_uppercase(), 100),
            item("3", "different.jpg", &"b".repeat(64), 100),
        ]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].media.len(), 2);
        assert_eq!(groups[0].reclaimable_bytes, 100);
    }

    #[test]
    fn ignores_invalid_hashes_and_singletons() {
        let groups = exact_groups([
            item("1", "one.jpg", "not-a-hash", 100),
            item("2", "two.jpg", &"c".repeat(64), 200),
        ]);
        assert!(groups.is_empty());
    }
}
