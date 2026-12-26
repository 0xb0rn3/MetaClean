//! Staged, explainable media duplicate analysis.
//!
//! File hashing and candidate blocking are in-tree. Video decoders can submit
//! five sampled, orientation-normalized frame fingerprints at 10/30/50/70/90%.
//! The module deliberately does not infer duplicate status from a single frame.
//! It never deletes or trashes media.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

const EDGE_BYTES: usize = 64 * 1024;
pub const FRAME_SAMPLE_POINTS: [u8; 5] = [10, 30, 50, 70, 90];
const FRAME_HAMMING_LIMIT: u32 = 8;
pub const DEFAULT_REVIEW_THRESHOLD: f64 = 0.88;

/// Hashes for one rotation-normalized, grayscale video frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameFingerprint {
    pub position_percent: u8,
    pub dhash: u64,
    pub phash: u64,
}

/// A decoded grayscale video frame supplied by a local media decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    /// Position in the source video, expressed from 0 through 100.
    pub position_percent: u8,
    /// Grayscale pixels after decoding and before orientation normalization.
    pub pixels: image::GrayImage,
}

/// Compute a 64-bit horizontal difference hash.
fn difference_hash(image: &image::GrayImage) -> u64 {
    let resized = image::imageops::resize(image, 9, 8, image::imageops::FilterType::Triangle);
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            if resized.get_pixel(x, y)[0] > resized.get_pixel(x + 1, y)[0] {
                hash |= 1u64 << (y * 8 + x);
            }
        }
    }
    hash
}

/// Compute a 64-bit perceptual hash from the low-frequency 2-D DCT.
fn perceptual_hash(image: &image::GrayImage) -> u64 {
    const SIZE: u32 = 32;
    const LOW_FREQUENCIES: usize = 8;
    let resized = image::imageops::resize(
        image,
        SIZE,
        SIZE,
        image::imageops::FilterType::Triangle,
    );
    let basis: [[f64; SIZE as usize]; LOW_FREQUENCIES] =
        std::array::from_fn(|frequency| {
            std::array::from_fn(|position| {
                let phase = ((2 * position + 1) * frequency) as f64
                    * std::f64::consts::PI
                    / (2.0 * f64::from(SIZE));
                phase.cos()
            })
        });

    let mut coefficients = [[0.0f64; LOW_FREQUENCIES]; LOW_FREQUENCIES];
    for (v, row) in coefficients.iter_mut().enumerate() {
        for (u, coefficient) in row.iter_mut().enumerate() {
            let mut sum = 0.0;
            for y in 0..SIZE {
                let vertical = basis[v][y as usize];
                for x in 0..SIZE {
                    sum += f64::from(resized.get_pixel(x, y)[0])
                        * vertical
                        * basis[u][x as usize];
                }
            }
            *coefficient = sum;
        }
    }

    // Exclude the DC coefficient so overall brightness does not dominate the
    // threshold. The 63 remaining coefficients define the median.
    let mut ac_coefficients = coefficients
        .iter()
        .flatten()
        .skip(1)
        .copied()
        .collect::<Vec<_>>();
    ac_coefficients.sort_by(f64::total_cmp);
    let median = ac_coefficients[ac_coefficients.len() / 2];

    let mut hash = 0u64;
    for (v, row) in coefficients.iter().enumerate() {
        for (u, coefficient) in row.iter().enumerate() {
            let bit = v * LOW_FREQUENCIES + u;
            if bit != 0 && *coefficient > median {
                hash |= 1u64 << bit;
            }
        }
    }
    hash
}

/// Fingerprint exactly five canonical video frames after applying the
/// container/display rotation. Rotation degrees are clockwise and must be
/// 0, 90, 180 or 270. Callers supply decoded grayscale frames locally; this
/// function performs no network requests and does not alter source media.
pub fn fingerprint_sampled_frames(
    frames: &[DecodedFrame],
    rotation_degrees: u16,
) -> Option<Vec<FrameFingerprint>> {
    if !matches!(rotation_degrees, 0 | 90 | 180 | 270)
        || frames.len() != FRAME_SAMPLE_POINTS.len()
    {
        return None;
    }

    let mut by_position = HashMap::with_capacity(frames.len());
    for frame in frames {
        if !FRAME_SAMPLE_POINTS.contains(&frame.position_percent)
            || frame.pixels.width() == 0
            || frame.pixels.height() == 0
            || by_position.insert(frame.position_percent, frame).is_some()
        {
            return None;
        }
    }

    let mut fingerprints = Vec::with_capacity(FRAME_SAMPLE_POINTS.len());
    for position in FRAME_SAMPLE_POINTS {
        let frame = by_position.get(&position)?;
        let normalized = match rotation_degrees {
            0 => frame.pixels.clone(),
            90 => image::imageops::rotate90(&frame.pixels),
            180 => image::imageops::rotate180(&frame.pixels),
            270 => image::imageops::rotate270(&frame.pixels),
            _ => return None,
        };
        fingerprints.push(FrameFingerprint {
            position_percent: position,
            dhash: difference_hash(&normalized),
            phash: perceptual_hash(&normalized),
        });
    }
    Some(fingerprints)
}

/// A compact audio fingerprint. It is an evidence input, not a deletion signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFingerprint {
    pub signature: u64,
}

/// Source metadata needed to build a fingerprint from an open reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintMetadata {
    pub path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub container: String,
    pub duration_ms: Option<u64>,
    pub has_video: bool,
    pub has_audio: bool,
}

/// File facts plus optional decoder-produced frame/audio evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaFingerprint {
    pub path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub container: String,
    pub duration_ms: Option<u64>,
    pub has_video: bool,
    pub has_audio: bool,
    pub blake3: String,
    pub edge_hash: String,
    pub frames: Vec<FrameFingerprint>,
    pub audio: Option<AudioFingerprint>,
    pub metadata_signature: String,
}

/// Explainable distance for one of the five canonical sample positions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameDistance {
    pub position_percent: u8,
    pub dhash_distance: u32,
    pub phash_distance: u32,
}

/// Evidence attached to every grouped pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairEvidence {
    pub exact_blake3_match: bool,
    pub edge_hash_match: bool,
    pub matching_frames: usize,
    pub frame_distances: Vec<FrameDistance>,
    pub median_frame_distance: Option<f64>,
    pub audio_hamming_distance: Option<u32>,
    pub video_similarity: f64,
    pub audio_similarity: f64,
    pub duration_similarity: f64,
    pub container_metadata_similarity: f64,
    pub filename_similarity: f64,
}

/// One pair in a review group, with an explicit score and reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicatePair {
    pub left: String,
    pub right: String,
    pub score: f64,
    pub reason: String,
    pub evidence: PairEvidence,
}

/// Union-find cluster of candidate duplicate media.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateCluster {
    pub members: Vec<String>,
    pub pairs: Vec<DuplicatePair>,
    pub best_score: f64,
}

/// Whole-library result. No operation in this module deletes media.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DedupReport {
    pub exact_duplicate_pairs: usize,
    pub candidate_pairs: usize,
    pub grouped_pairs: Vec<DuplicatePair>,
    pub clusters: Vec<DuplicateCluster>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CandidateKey {
    container: String,
    size_bucket: u32,
    duration_bucket: u64,
}

/// BLAKE3 full file hash plus first/last 64 KiB blocking signature.
pub fn fingerprint_file(
    path: &Path,
    container: impl Into<String>,
    duration_ms: Option<u64>,
    has_video: bool,
    has_audio: bool,
) -> Result<MediaFingerprint, std::io::Error> {
    let mut file = File::open(path)?;
    let size_bytes = file.metadata()?.len();
    let filename = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    fingerprint_reader(
        &mut file,
        FingerprintMetadata {
            path: path.to_string_lossy().into_owned(),
            filename,
            size_bytes,
            container: container.into(),
            duration_ms,
            has_video,
            has_audio,
        },
    )
}

/// Build a complete fingerprint from an already-open local file descriptor.
/// Android passes a read-only MediaStore descriptor here; desktop passes a
/// normal file. The descriptor is rewound before returning.
pub fn fingerprint_reader<R: Read + Seek>(
    reader: &mut R,
    metadata: FingerprintMetadata,
) -> Result<MediaFingerprint, std::io::Error> {
    let FingerprintMetadata {
        path,
        filename,
        size_bytes,
        container,
        duration_ms,
        has_video,
        has_audio,
    } = metadata;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0u8; 128 * 1024];
    reader.seek(SeekFrom::Start(0))?;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 { break; }
        hasher.update(&buffer[..count]);
    }

    let edge_len = usize::try_from(size_bytes.min(EDGE_BYTES as u64)).unwrap_or(EDGE_BYTES);
    let mut edge_hasher = blake3::Hasher::new();
    edge_hasher.update(&size_bytes.to_le_bytes());
    reader.seek(SeekFrom::Start(0))?;
    let mut edge = vec![0u8; edge_len];
    reader.read_exact(&mut edge)?;
    edge_hasher.update(&edge);
    if size_bytes > EDGE_BYTES as u64 {
        reader.seek(SeekFrom::End(-(EDGE_BYTES as i64)))?;
        let mut tail = vec![0u8; EDGE_BYTES];
        reader.read_exact(&mut tail)?;
        edge_hasher.update(&tail);
    }
    reader.seek(SeekFrom::Start(0))?;
    Ok(MediaFingerprint {
        path,
        filename,
        size_bytes,
        container,
        duration_ms,
        has_video,
        has_audio,
        blake3: hasher.finalize().to_hex().to_string(),
        edge_hash: edge_hasher.finalize().to_hex().to_string(),
        frames: Vec::new(),
        audio: None,
        metadata_signature: String::new(),
    })
}

fn candidate_key(item: &MediaFingerprint) -> CandidateKey {
    CandidateKey {
        container: if item.has_video { "video".to_string() } else { item.container.clone() },
        // Re-encoded videos can vary greatly in size. Use duration blocking
        // for video, while still retaining size blocking for still images.
        size_bucket: if item.has_video { 0 } else { item.size_bytes.max(1).ilog2() },
        duration_bucket: item.duration_ms.unwrap_or(u64::MAX) / 10_000,
    }
}

fn pair_indices(items: &[MediaFingerprint]) -> HashSet<(usize, usize)> {
    const MAX_CANDIDATE_PAIRS: usize = 100_000;
    let mut blocks: HashMap<CandidateKey, Vec<usize>> = HashMap::new();
    let mut video_duration: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut edges: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        blocks.entry(candidate_key(item)).or_default().push(index);
        if item.has_video && let Some(duration) = item.duration_ms {
            video_duration.entry(duration / 10_000).or_default().push(index);
        }
        edges.entry(item.edge_hash.as_str()).or_default().push(index);
    }
    let mut pairs = HashSet::new();
    for members in blocks.values().chain(video_duration.values()).chain(edges.values()) {
        for left in 0..members.len() {
            for right in (left + 1)..members.len() {
                if pairs.len() >= MAX_CANDIDATE_PAIRS {
                    return pairs;
                }
                let a = members[left];
                let b = members[right];
                pairs.insert((a.min(b), a.max(b)));
            }
        }
    }
    pairs
}

fn hamming(left: u64, right: u64) -> u32 { (left ^ right).count_ones() }

fn median(values: &mut [u32]) -> Option<f64> {
    if values.is_empty() { return None; }
    values.sort_unstable();
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 0 {
        (f64::from(values[middle - 1]) + f64::from(values[middle])) / 2.0
    } else {
        f64::from(values[middle])
    })
}

fn frame_evidence(left: &MediaFingerprint, right: &MediaFingerprint) -> (usize, Vec<FrameDistance>, Option<f64>, f64) {
    let mut distances = Vec::new();
    let mut combined = Vec::new();
    let mut matches = 0usize;
    for point in FRAME_SAMPLE_POINTS {
        let a = left.frames.iter().find(|frame| frame.position_percent == point);
        let b = right.frames.iter().find(|frame| frame.position_percent == point);
        if let (Some(a), Some(b)) = (a, b) {
            let d = hamming(a.dhash, b.dhash);
            let p = hamming(a.phash, b.phash);
            if d <= FRAME_HAMMING_LIMIT && p <= FRAME_HAMMING_LIMIT { matches += 1; }
            combined.push((d + p) / 2);
            distances.push(FrameDistance { position_percent: point, dhash_distance: d, phash_distance: p });
        }
    }
    let median_distance = median(&mut combined);
    let similarity = median_distance.map(|value| (1.0 - value / 64.0).clamp(0.0, 1.0)).unwrap_or_else(|| {
        if !left.has_video && !right.has_video { 1.0 } else { 0.0 }
    });
    (matches, distances, median_distance, similarity)
}

fn audio_similarity(left: &MediaFingerprint, right: &MediaFingerprint) -> (Option<u32>, f64) {
    match (left.audio, right.audio) {
        (Some(a), Some(b)) => {
            let distance = hamming(a.signature, b.signature);
            (Some(distance), 1.0 - f64::from(distance) / 64.0)
        }
        (None, None) if !left.has_audio && !right.has_audio => (None, 1.0),
        (None, None) => (None, 0.0),
        _ => (None, 0.0),
    }
}

fn duration_similarity(left: &MediaFingerprint, right: &MediaFingerprint) -> f64 {
    match (left.duration_ms, right.duration_ms) {
        (Some(a), Some(b)) if a.max(b) > 0 => a.min(b) as f64 / a.max(b) as f64,
        (None, None) => 1.0,
        _ => 0.0,
    }
}

fn container_similarity(left: &MediaFingerprint, right: &MediaFingerprint) -> f64 {
    if left.container != right.container { return 0.0; }
    if left.metadata_signature.is_empty() || right.metadata_signature.is_empty() { return 1.0; }
    if left.metadata_signature == right.metadata_signature { 1.0 } else { 0.5 }
}

fn filename_similarity(left: &str, right: &str) -> f64 {
    let tokens = |name: &str| -> HashSet<String> {
        name.to_ascii_lowercase().split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty()).map(str::to_string).collect()
    };
    let a = tokens(left);
    let b = tokens(right);
    if a.is_empty() && b.is_empty() { return 0.0; }
    let intersection = a.intersection(&b).count() as f64;
    let union = a.union(&b).count() as f64;
    if union == 0.0 { 0.0 } else { intersection / union }
}

fn valid_samples(item: &MediaFingerprint) -> bool {
    item.frames.len() == FRAME_SAMPLE_POINTS.len()
        && FRAME_SAMPLE_POINTS.iter().all(|point| item.frames.iter().filter(|frame| frame.position_percent == *point).count() == 1)
}

/// Score a non-exact candidate using the review weights specified by MetaClean.
pub fn compare_candidate(left: &MediaFingerprint, right: &MediaFingerprint) -> Option<DuplicatePair> {
    if !valid_samples(left) || !valid_samples(right) {
        if left.has_video || right.has_video { return None; }
        if left.has_audio && right.has_audio && left.audio.is_none() && right.audio.is_none() { return None; }
    }
    let (matching_frames, frame_distances, median_distance, video_similarity) = frame_evidence(left, right);
    let (audio_hamming_distance, audio_sim) = audio_similarity(left, right);
    let duration_sim = duration_similarity(left, right);
    let container_sim = container_similarity(left, right);
    let name_sim = filename_similarity(&left.filename, &right.filename);
    // Video frame scans currently have no audio fingerprint. In that case,
    // omit the audio weight instead of silently rewarding two unmeasured
    // audio tracks as a perfect match.
    let score = if audio_hamming_distance.is_some() {
        (0.45 * video_similarity + 0.25 * audio_sim + 0.15 * duration_sim
            + 0.10 * container_sim + 0.05 * name_sim).clamp(0.0, 1.0)
    } else {
        ((0.45 * video_similarity + 0.15 * duration_sim
            + 0.10 * container_sim + 0.05 * name_sim) / 0.75).clamp(0.0, 1.0)
    };
    if score < DEFAULT_REVIEW_THRESHOLD { return None; }

    let reason = if !frame_distances.is_empty() {
        format!("{matching_frames}/5 frames within Hamming ≤ {FRAME_HAMMING_LIMIT}; median frame distance {:.1}", median_distance.unwrap_or(64.0))
    } else if let Some(distance) = audio_hamming_distance {
        format!("audio fingerprint match (Hamming distance {distance})")
    } else {
        "matching duration, container metadata and file evidence".to_string()
    };
    Some(DuplicatePair {
        left: left.path.clone(), right: right.path.clone(), score, reason,
        evidence: PairEvidence {
            exact_blake3_match: false,
            edge_hash_match: left.edge_hash == right.edge_hash,
            matching_frames, frame_distances, median_frame_distance: median_distance,
            audio_hamming_distance, video_similarity, audio_similarity: audio_sim,
            duration_similarity: duration_sim, container_metadata_similarity: container_sim,
            filename_similarity: name_sim,
        },
    })
}

fn exact_pairs(items: &[MediaFingerprint]) -> Vec<DuplicatePair> {
    let mut groups: HashMap<(u64, &str), Vec<usize>> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        groups.entry((item.size_bytes, item.blake3.as_str())).or_default().push(index);
    }
    let mut pairs = Vec::new();
    for indices in groups.values() {
        if indices.len() < 2 { continue; }
        for left in 0..indices.len() {
            for right in (left + 1)..indices.len() {
                let a = &items[indices[left]];
                let b = &items[indices[right]];
                let evidence = PairEvidence {
                    exact_blake3_match: true, edge_hash_match: a.edge_hash == b.edge_hash,
                    matching_frames: 0, frame_distances: Vec::new(), median_frame_distance: None,
                    audio_hamming_distance: None, video_similarity: 1.0, audio_similarity: 1.0,
                    duration_similarity: 1.0, container_metadata_similarity: 1.0,
                    filename_similarity: filename_similarity(&a.filename, &b.filename),
                };
                pairs.push(DuplicatePair {
                    left: a.path.clone(), right: b.path.clone(), score: 1.0,
                    reason: "exact BLAKE3".to_string(), evidence,
                });
            }
        }
    }
    pairs
}

fn union_find(items: &[MediaFingerprint], pairs: &[DuplicatePair]) -> Vec<DuplicateCluster> {
    let by_path: HashMap<&str, usize> = items.iter().enumerate().map(|(i, item)| (item.path.as_str(), i)).collect();
    let mut parent: Vec<usize> = (0..items.len()).collect();
    fn root(parent: &mut [usize], mut index: usize) -> usize {
        while parent[index] != index {
            parent[index] = parent[parent[index]];
            index = parent[index];
        }
        index
    }
    for pair in pairs {
        if let (Some(&a), Some(&b)) = (by_path.get(pair.left.as_str()), by_path.get(pair.right.as_str())) {
            let left = root(&mut parent, a);
            let right = root(&mut parent, b);
            if left != right { parent[right] = left; }
        }
    }
    let mut members: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        let cluster = root(&mut parent, index);
        members.entry(cluster).or_default().push(item.path.clone());
    }
    let mut clusters = Vec::new();
    for paths in members.into_values().filter(|paths| paths.len() > 1) {
        let path_set: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let group_pairs: Vec<_> = pairs.iter().filter(|pair| path_set.contains(pair.left.as_str()) && path_set.contains(pair.right.as_str())).cloned().collect();
        let best_score = group_pairs.iter().map(|pair| pair.score).fold(0.0, f64::max);
        clusters.push(DuplicateCluster { members: paths, pairs: group_pairs, best_score });
    }
    clusters
}

/// Run exact BLAKE3 first, then blocked frame/audio near-duplicate review.
pub fn scan(items: &[MediaFingerprint], threshold: f64) -> DedupReport {
    let mut grouped_pairs = exact_pairs(items);
    let exact_pairs_count = grouped_pairs.len();
    let exact_indices: HashSet<(usize, usize)> = {
        let by_path: HashMap<&str, usize> = items.iter().enumerate().map(|(i, item)| (item.path.as_str(), i)).collect();
        grouped_pairs.iter().filter_map(|pair| {
            let a = *by_path.get(pair.left.as_str())?;
            let b = *by_path.get(pair.right.as_str())?;
            Some((a.min(b), a.max(b)))
        }).collect()
    };
    let candidates = pair_indices(items);
    let candidate_count = candidates.len();
    for (left, right) in candidates {
        if exact_indices.contains(&(left, right)) { continue; }
        if let Some(pair) = compare_candidate(&items[left], &items[right])
            && pair.score >= threshold
        {
            grouped_pairs.push(pair);
        }
    }
    grouped_pairs.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.left.cmp(&b.left)).then_with(|| a.right.cmp(&b.right)));
    let clusters = union_find(items, &grouped_pairs);
    DedupReport {
        exact_duplicate_pairs: exact_pairs_count,
        candidate_pairs: candidate_count,
        grouped_pairs,
        clusters,
    }
}


/// Render an explainable, read-only summary of exact and perceptual candidates.
pub fn format_explanation(report: &DedupReport) -> String {
    let mut lines = vec![
        format!("{} exact duplicate pairs · {} review candidates", report.exact_duplicate_pairs, report.grouped_pairs.len().saturating_sub(report.exact_duplicate_pairs)),
        format!("{} candidate comparisons evaluated", report.candidate_pairs),
        "Visual similarity is evidence for review only. This report never deletes or trashes media.".to_string(),
    ];
    for (index, cluster) in report.clusters.iter().take(100).enumerate() {
        lines.push(format!(
            "{}. {} files · best match {:.0}%",
            index + 1,
            cluster.members.len(),
            cluster.best_score * 100.0
        ));
        for pair in cluster.pairs.iter().take(8) {
            lines.push(format!(
                "   {} ↔ {} · {:.0}% · {}",
                pair.left,
                pair.right,
                pair.score * 100.0,
                pair.reason
            ));
        }
    }
    if report.clusters.len() > 100 {
        lines.push(format!("… {} more groups not shown", report.clusters.len() - 100));
    }
    lines.join("\n")
}

#[cfg(feature = "dedup-sqlite")]
pub mod sqlite;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(path: &str, hash: &str) -> MediaFingerprint {
        MediaFingerprint {
            path: path.into(), filename: path.into(), size_bytes: 4096, container: "mp4".into(),
            duration_ms: Some(10_000), has_video: true, has_audio: false,
            blake3: hash.into(), edge_hash: "edges".into(),
            frames: FRAME_SAMPLE_POINTS.iter().map(|point| FrameFingerprint { position_percent: *point, dhash: 0x1234, phash: 0x4321 }).collect(),
            audio: None, metadata_signature: "video-track".into(),
        }
    }

    #[test]
    fn exact_blake3_pairs_have_perfect_score_and_reason() {
        let report = scan(&[sample("a.mp4", "same"), sample("b.mp4", "same")], 0.99);
        assert_eq!(report.exact_duplicate_pairs, 1);
        assert_eq!(report.grouped_pairs[0].score, 1.0);
        assert_eq!(report.grouped_pairs[0].reason, "exact BLAKE3");
    }

    #[test]
    fn five_frame_near_match_has_explainable_evidence() {
        let a = sample("a.mp4", "hash-a");
        let mut b = sample("b.mp4", "hash-b");
        b.frames[4].dhash = 0x1234 ^ 0x1ff;
        b.frames[4].phash = 0x4321 ^ 0x1ff;
        let pair = compare_candidate(&a, &b).unwrap();
        assert_eq!(pair.evidence.frame_distances.len(), 5);
        assert_eq!(pair.evidence.matching_frames, 4);
        assert!(pair.reason.contains("4/5 frames"));
    }

    #[test]
    fn audio_only_matches_are_supported() {
        let mut a = sample("a.wav", "hash-a");
        a.has_video = false; a.has_audio = true; a.frames.clear();
        a.container = "wave".into(); a.duration_ms = None;
        a.audio = Some(AudioFingerprint { signature: 0x55 });
        let mut b = a.clone();
        b.path = "b.wav".into(); b.filename = "b.wav".into(); b.blake3 = "hash-b".into();
        b.audio = Some(AudioFingerprint { signature: 0x55 });
        assert!(compare_candidate(&a, &b).is_some());
    }

    #[test]
    fn threshold_regression_rejects_weak_pair() {
        let a = sample("a.mp4", "hash-a");
        let mut b = sample("b.mp4", "hash-b");
        b.frames.iter_mut().for_each(|frame| { frame.dhash = !frame.dhash; frame.phash = !frame.phash; });
        assert!(compare_candidate(&a, &b).is_none());
    }

 
    #[test]
    fn sampled_frame_hashes_require_five_positions_and_normalize_rotation() {
        use image::imageops;
        let original = image::GrayImage::from_fn(32, 24, |x, y| {
            image::Luma([((x * 11 + y * 17 + (x * y) % 31) % 255) as u8])
        });
        let base = FRAME_SAMPLE_POINTS.iter().map(|point| DecodedFrame {
            position_percent: *point,
            pixels: original.clone(),
        }).collect::<Vec<_>>();
        let rotated = FRAME_SAMPLE_POINTS.iter().map(|point| DecodedFrame {
            position_percent: *point,
            pixels: imageops::rotate270(&original),
        }).collect::<Vec<_>>();
        assert_eq!(
            fingerprint_sampled_frames(&base, 0).unwrap(),
            fingerprint_sampled_frames(&rotated, 90).unwrap()
        );
        assert!(fingerprint_sampled_frames(&base[..4], 0).is_none());
    }

    #[test]
    fn video_candidate_blocking_does_not_require_similar_file_sizes() {
        let mut left = sample("camera-a.mp4", "hash-a");
        left.edge_hash = "different-edge-a".into();
        let mut right = sample("messenger-copy.mp4", "hash-b");
        right.size_bytes = 80 * 1024 * 1024;
        right.edge_hash = "different-edge-b".into();
        right.duration_ms = Some(10_300);

        let report = scan(&[left, right], DEFAULT_REVIEW_THRESHOLD);
        assert_eq!(report.candidate_pairs, 1);
        assert_eq!(report.grouped_pairs.len(), 1);
        assert!(!report.grouped_pairs[0].evidence.exact_blake3_match);
        assert_eq!(report.grouped_pairs[0].evidence.frame_distances.len(), 5);
    }

    #[test]
    fn exact_recall_is_independent_of_filename() {
        let report = scan(&[sample("camera.mp4", "same"), sample("messenger.mp4", "same"), sample("third.mp4", "other")], 0.99);
        assert_eq!(report.exact_duplicate_pairs, 1);
        assert_eq!(report.clusters.len(), 1);
    }
}
