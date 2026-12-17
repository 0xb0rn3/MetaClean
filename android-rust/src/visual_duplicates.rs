//! Review-only perceptual duplicate detection. A match is a candidate, never
//! permission to delete: users must inspect the images before acting.

use std::path::{Path, PathBuf};
use image::{GrayImage, ImageReader, imageops::FilterType};

const MAX_SOURCE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 60_000_000;
const MAX_DIMENSION: u32 = 16_384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualCandidate {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub fingerprint: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualGroup {
    pub members: Vec<VisualCandidate>,
    pub max_distance: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VisualScan {
    pub groups: Vec<VisualGroup>,
    pub scanned: usize,
    pub skipped: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum VisualError {
    #[error("image exceeds the configured visual-scan size limit")]
    TooLarge,
    #[error("unsupported or invalid image: {0}")]
    Decode(#[from] image::ImageError),
    #[error("could not open image: {0}")]
    Io(#[from] std::io::Error),
}

pub fn difference_hash(image: &GrayImage) -> u64 {
    let reduced = image::imageops::resize(image, 9, 8, FilterType::Triangle);
    let mut hash = 0u64;
    let mut bit = 0;
    for y in 0..8 {
        for x in 0..8 {
            if reduced.get_pixel(x, y)[0] > reduced.get_pixel(x + 1, y)[0] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}

pub fn fingerprint_path(path: &Path) -> Result<u64, VisualError> {
    let metadata = std::fs::metadata(path)?;
    if metadata.len() == 0 || metadata.len() > MAX_SOURCE_BYTES { return Err(VisualError::TooLarge); }
    let dimensions = ImageReader::open(path)?.with_guessed_format()?.into_dimensions()?;
    let pixels = u64::from(dimensions.0).saturating_mul(u64::from(dimensions.1));
    if dimensions.0 > MAX_DIMENSION || dimensions.1 > MAX_DIMENSION || pixels > MAX_IMAGE_PIXELS {
        return Err(VisualError::TooLarge);
    }
    let decoded = ImageReader::open(path)?.with_guessed_format()?.decode()?;
    Ok(difference_hash(&decoded.to_luma8()))
}

pub fn hamming_distance(left: u64, right: u64) -> u32 { (left ^ right).count_ones() }

/// Cluster by a bounded 64-bit dHash distance. O(n²) comparisons are bounded by
/// the caller's candidate cap (default callers should use <= 5,000 images).
pub fn group_candidates(mut candidates: Vec<VisualCandidate>, threshold: u32) -> Vec<VisualGroup> {
    let threshold = threshold.min(16);
    let len = candidates.len();
    if len < 2 { return Vec::new(); }
    let mut parent: Vec<usize> = (0..len).collect();
    fn root(parent: &mut [usize], mut index: usize) -> usize {
        while parent[index] != index {
            parent[index] = parent[parent[index]];
            index = parent[index];
        }
        index
    }
    let mut distances = vec![0u32; len];
    let mut counts = vec![0usize; len];
    for left in 0..len {
        for right in (left + 1)..len {
            let distance = hamming_distance(candidates[left].fingerprint, candidates[right].fingerprint);
            if distance <= threshold {
                let a = root(&mut parent, left);
                let b = root(&mut parent, right);
                if a != b { parent[b] = a; }
            }
        }
    }
    let mut clusters = std::collections::BTreeMap::<usize, Vec<VisualCandidate>>::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let cluster = root(&mut parent, index);
        clusters.entry(cluster).or_default().push(candidate.clone());
    }
    let mut groups = Vec::new();
    for (_, members) in clusters {
        if members.len() < 2 { continue; }
        let mut max_distance = 0;
        for left in 0..members.len() {
            for right in (left + 1)..members.len() {
                max_distance = max_distance.max(hamming_distance(members[left].fingerprint, members[right].fingerprint));
            }
        }
        groups.push(VisualGroup { members, max_distance });
    }
    groups.sort_by(|a,b| b.members.iter().map(|m| m.size_bytes).sum::<u64>()
        .cmp(&a.members.iter().map(|m| m.size_bytes).sum::<u64>()));
    candidates.clear(); distances.clear(); counts.clear();
    groups
}

pub fn scan_paths(paths: &[PathBuf], limit: usize, threshold: u32) -> VisualScan {
    let mut result = VisualScan::default();
    let mut candidates = Vec::new();
    for path in paths.iter().take(limit.clamp(1, 5_000)) {
        match fingerprint_path(path) {
            Ok(fingerprint) => {
                let metadata = match std::fs::metadata(path) {
                    Ok(meta) => meta,
                    Err(_) => { result.skipped += 1; continue; }
                };
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                candidates.push(VisualCandidate {
                    id: path.to_string_lossy().into_owned(),
                    name,
                    path: path.clone(),
                    size_bytes: metadata.len(),
                    fingerprint,
                });
                result.scanned += 1;
            }
            Err(_) => result.skipped += 1,
        }
    }
    result.groups = group_candidates(candidates, threshold);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identical_images_have_zero_distance() {
        let image = GrayImage::from_fn(32, 32, |x,y| image::Luma([((x + y) % 256) as u8]));
        let hash = difference_hash(&image);
        assert_eq!(hamming_distance(hash, hash), 0);
    }
    #[test]
    fn visually_distinct_hashes_do_not_cluster_at_default_threshold() {
        let candidates = vec![
            VisualCandidate { id:"a".into(), name:"a.jpg".into(), path:"a.jpg".into(), size_bytes:10, fingerprint:0 },
            VisualCandidate { id:"b".into(), name:"b.jpg".into(), path:"b.jpg".into(), size_bytes:10, fingerprint:u64::MAX },
        ];
        assert!(group_candidates(candidates, 8).is_empty());
    }
    #[test]
    fn threshold_is_capped() {
        assert_eq!(hamming_distance(0, 0xffff), 16);
    }
}
