//! Multi-stage, review-only visual similarity scanning.
//!
//! SHA-256 exact duplicates remain a separate cleanup workflow. Visual groups
//! only identify candidates: this module never moves, edits, or deletes files.

use std::io::{BufRead, Seek};
use std::path::PathBuf;
#[cfg(feature = "visual-ai")]
use std::sync::{Mutex, OnceLock};

use image::{DynamicImage, GrayImage, ImageReader, RgbImage, imageops::FilterType};

const MAX_SOURCE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 60_000_000;
const MAX_DIMENSION: u32 = 16_384;
const MAX_SCAN_ITEMS: usize = 5_000;
const DHASH_THRESHOLD: u32 = 5;
const PHASH_THRESHOLD: u32 = 7;
const AI_COSINE_THRESHOLD: f32 = 0.97;
const AI_PREFILTER_HASH_DISTANCE: u32 = 18;
const AI_SIGNATURE_BITS: usize = 128;
const AI_SIGNATURE_CANDIDATE_DISTANCE: u32 = 18;
const AI_EMBEDDING_DIM: usize = 1_024;
const AI_INPUT_SIDE: u32 = 224;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualSource {
    /// Desktop file path or Android MediaStore content URI.
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualCandidate {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub difference_hash: u64,
    pub perceptual_hash: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VisualGroup {
    pub members: Vec<VisualCandidate>,
    pub max_difference_distance: u32,
    pub max_perceptual_distance: u32,
    pub best_ai_similarity: Option<f32>,
    /// Human-readable match sources, for example ["dHash", "pHash", "AI"].
    pub matched_by: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VisualScan {
    pub groups: Vec<VisualGroup>,
    pub scanned: usize,
    pub skipped: usize,
    pub limit_reached: bool,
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

/// 64-bit difference hash. Robust to many changes in encoding and image size.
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

/// 64-bit low-frequency DCT hash. This is complementary to dHash and is more
/// tolerant of modest brightness, contrast and recompression changes.
pub fn perceptual_hash(image: &GrayImage) -> u64 {
    const SIDE: usize = 32;
    const LOW: usize = 8;
    static COSINE: std::sync::OnceLock<[[f32; SIDE]; LOW]> = std::sync::OnceLock::new();
    let cosine = COSINE.get_or_init(|| {
        let mut table = [[0.0f32; SIDE]; LOW];
        for (frequency, row) in table.iter_mut().enumerate() {
            for (position, value) in row.iter_mut().enumerate() {
                *value = (((2 * position + 1) as f32 * frequency as f32 * std::f32::consts::PI)
                    / (2.0 * SIDE as f32)).cos();
            }
        }
        table
    });
    let reduced = image::imageops::resize(image, SIDE as u32, SIDE as u32, FilterType::Lanczos3);

    // Separable 2-D DCT: O(LOW * SIDE^2) rather than re-reading every pixel
    // for every coefficient. The hash remains the same low-frequency 8x8 DCT.
    let mut horizontal = [[0.0f32; LOW]; SIDE];
    for y in 0..SIDE {
        for frequency in 0..LOW {
            let mut sum = 0.0f32;
            for x in 0..SIDE {
                sum += f32::from(reduced.get_pixel(x as u32, y as u32)[0])
                    * cosine[frequency][x];
            }
            horizontal[y][frequency] = sum;
        }
    }

    let mut coefficients = [0.0f32; LOW * LOW];
    for vertical in 0..LOW {
        for horizontal_frequency in 0..LOW {
            let mut sum = 0.0f32;
            for y in 0..SIDE {
                sum += horizontal[y][horizontal_frequency] * cosine[vertical][y];
            }
            coefficients[vertical * LOW + horizontal_frequency] = sum;
        }
    }

    // Ignore the DC coefficient when deriving the median threshold.
    let mut sorted = coefficients[1..].to_vec();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    coefficients.iter().enumerate().fold(0u64, |hash, (bit, value)| {
        if *value > median { hash | (1u64 << bit) } else { hash }
    })
}

pub fn hamming_distance(left: u64, right: u64) -> u32 {
    (left ^ right).count_ones()
}

pub fn cosine_similarity(left: &[f32], right: &[f32]) -> f32 {
    if left.len() != right.len() || left.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut left_norm = 0.0f32;
    let mut right_norm = 0.0f32;
    for (a, b) in left.iter().zip(right) {
        dot += a * b;
        left_norm += a * a;
        right_norm += b * b;
    }
    let denominator = (left_norm * right_norm).sqrt();
    if denominator <= f32::EPSILON { 0.0 } else { dot / denominator }
}

fn ai_hyperplanes() -> &'static Vec<Vec<i8>> {
    static PLANES: std::sync::OnceLock<Vec<Vec<i8>>> = std::sync::OnceLock::new();
    PLANES.get_or_init(|| {
        let mut state = 0x4d45_5441_434c_4541u64;
        let mut planes = Vec::with_capacity(AI_SIGNATURE_BITS);
        for _ in 0..AI_SIGNATURE_BITS {
            let mut plane = Vec::with_capacity(AI_EMBEDDING_DIM);
            for _ in 0..AI_EMBEDDING_DIM {
                // Deterministic Rademacher random projections: each weight is
                // -1 or +1. No random dependency or per-run instability.
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                plane.push(if state & 1 == 0 { -1 } else { 1 });
            }
            planes.push(plane);
        }
        planes
    })
}

fn ai_signature(embedding: &[f32]) -> u128 {
    let mut signature = 0u128;
    for (bit, plane) in ai_hyperplanes().iter().enumerate() {
        let dot = embedding
            .iter()
            .zip(plane)
            .map(|(value, weight)| *value * f32::from(*weight))
            .sum::<f32>();
        if dot >= 0.0 {
            signature |= 1u128 << bit;
        }
    }
    signature
}

fn checked_dimensions(width: u32, height: u32) -> Result<(), VisualError> {
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION
        || pixels > MAX_IMAGE_PIXELS
    {
        return Err(VisualError::TooLarge);
    }
    Ok(())
}

fn image_hashes(decoded: &DynamicImage) -> (u64, u64) {
    let gray = decoded.to_luma8();
    (difference_hash(&gray), perceptual_hash(&gray))
}

#[cfg(feature = "visual-ai")]
struct VisualAiEngine {
    model: tract::prelude::Runnable,
}

#[cfg(feature = "visual-ai")]
static VISUAL_AI_ENGINE: OnceLock<Result<Mutex<VisualAiEngine>, String>> = OnceLock::new();

#[cfg(feature = "visual-ai")]
impl VisualAiEngine {
    fn load() -> Result<Self, String> {
        const MODEL: &[u8] = include_bytes!("../models/mnv3s_feat_fp16.onnx");
        use tract::prelude::*;

        let model = tract::onnx()
            .map_err(|error| format!("Could not initialise the offline vision engine: {error}"))?
            .load_buffer(MODEL)
            .map_err(|error| format!("The embedded vision model could not be read: {error}"))?
            .into_model()
            .map_err(|error| format!("The embedded vision model could not be prepared: {error}"))?
            .into_runnable()
            .map_err(|error| format!("The embedded vision model could not start: {error}"))?;

        Ok(Self { model })
    }

    /// Load and optimise the embedded model once per process. Repeated gallery
    /// scans reuse the same Rust inference plan instead of rebuilding it.
    fn shared() -> Result<&'static Mutex<Self>, String> {
        match VISUAL_AI_ENGINE.get_or_init(|| Self::load().map(Mutex::new)) {
            Ok(engine) => Ok(engine),
            Err(error) => Err(error.clone()),
        }
    }

    fn embedding(&self, image: &RgbImage) -> Result<Vec<f32>, String> {
        use tract::prelude::*;

        let resized = image::imageops::resize(
            image,
            AI_INPUT_SIDE,
            AI_INPUT_SIDE,
            FilterType::Triangle,
        );
        let plane_size = (AI_INPUT_SIDE * AI_INPUT_SIDE) as usize;
        let mut values = vec![0.0f32; 3 * plane_size];
        let mean = [0.485f32, 0.456, 0.406];
        let std = [0.229f32, 0.224, 0.225];

        for y in 0..AI_INPUT_SIDE {
            for x in 0..AI_INPUT_SIDE {
                let pixel = resized.get_pixel(x, y).0;
                let offset = (y * AI_INPUT_SIDE + x) as usize;
                for channel in 0..3 {
                    values[channel * plane_size + offset] =
                        (f32::from(pixel[channel]) / 255.0 - mean[channel]) / std[channel];
                }
            }
        }

        let mut bytes = Vec::with_capacity(values.len() * std::mem::size_of::<f32>());
        for value in values {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        let input = Tensor::from_bytes(
            DatumType::F32,
            &[1, 3, AI_INPUT_SIDE as usize, AI_INPUT_SIDE as usize],
            &bytes,
        )
        .map_err(|error| format!("Could not prepare an image for visual comparison: {error}"))?;

        let outputs = self
            .model
            .run([input])
            .map_err(|error| format!("Offline image comparison failed: {error}"))?;
        let (datum_type, shape, output_bytes) = outputs
            .first()
            .ok_or_else(|| "The offline vision model returned no image features.".to_string())?
            .as_bytes()
            .map_err(|error| format!("Could not read image features: {error}"))?;
        if datum_type != DatumType::F32 || shape != [1, AI_EMBEDDING_DIM]
            || output_bytes.len() != AI_EMBEDDING_DIM * 4
        {
            return Err(format!(
                "The offline vision model returned unexpected output ({datum_type:?}, {shape:?})."
            ));
        }

        let (output_chunks, remainder) = output_bytes.as_chunks::<4>();
        if !remainder.is_empty() {
            return Err("The offline vision model returned incomplete image features.".into());
        }
        let mut embedding = output_chunks
            .iter()
            .map(|chunk| f32::from_ne_bytes(*chunk))
            .collect::<Vec<_>>();
        let norm = embedding.iter().map(|value| value * value).sum::<f32>().sqrt();
        if !norm.is_finite() || norm <= f32::EPSILON
            || embedding.iter().any(|value| !value.is_finite())
        {
            return Err("The offline vision model returned invalid image features.".into());
        }
        for value in &mut embedding {
            *value /= norm;
        }
        Ok(embedding)
    }
}

#[derive(Clone)]
struct ScannedImage {
    candidate: VisualCandidate,
    source_index: usize,
    #[cfg(feature = "visual-ai")]
    embedding: Vec<f32>,
    #[cfg(feature = "visual-ai")]
    ai_signature: u128,
}

fn root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn build_groups(mut images: Vec<ScannedImage>) -> Vec<VisualGroup> {
    let len = images.len();
    if len < 2 { return Vec::new(); }
    let mut parent: Vec<usize> = (0..len).collect();

    for left in 0..len {
        for right in (left + 1)..len {
            let d_distance = hamming_distance(
                images[left].candidate.difference_hash,
                images[right].candidate.difference_hash,
            );
            let p_distance = hamming_distance(
                images[left].candidate.perceptual_hash,
                images[right].candidate.perceptual_hash,
            );
            #[cfg(feature = "visual-ai")]
            let ai_close = !images[left].embedding.is_empty()
                && !images[right].embedding.is_empty()
                && (images[left].ai_signature ^ images[right].ai_signature)
                    .count_ones() <= AI_SIGNATURE_CANDIDATE_DISTANCE;
            #[cfg(not(feature = "visual-ai"))]
            let ai_close = false;

            let ai_match = if ai_close {
                #[cfg(feature = "visual-ai")]
                { cosine_similarity(&images[left].embedding, &images[right].embedding) >= AI_COSINE_THRESHOLD }
                #[cfg(not(feature = "visual-ai"))]
                { false }
            } else {
                false
            };

            if d_distance <= DHASH_THRESHOLD || p_distance <= PHASH_THRESHOLD || ai_match {
                let a = root(&mut parent, left);
                let b = root(&mut parent, right);
                if a != b { parent[b] = a; }
            }
        }
    }

    let mut clusters = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for index in 0..len {
        let cluster = root(&mut parent, index);
        clusters.entry(cluster).or_default().push(index);
    }

    let mut groups = Vec::new();
    for indices in clusters.into_values().filter(|members| members.len() > 1) {
        let mut max_difference_distance = 0;
        let mut max_perceptual_distance = 0;
        let mut best_ai_similarity: Option<f32> = None;
        let mut matched_dhash = false;
        let mut matched_phash = false;
        let mut matched_ai = false;

        for left in 0..indices.len() {
            for right in (left + 1)..indices.len() {
                let a = &images[indices[left]];
                let b = &images[indices[right]];
                let d_distance = hamming_distance(
                    a.candidate.difference_hash,
                    b.candidate.difference_hash,
                );
                let p_distance = hamming_distance(
                    a.candidate.perceptual_hash,
                    b.candidate.perceptual_hash,
                );
                max_difference_distance = max_difference_distance.max(d_distance);
                max_perceptual_distance = max_perceptual_distance.max(p_distance);
                matched_dhash |= d_distance <= DHASH_THRESHOLD;
                matched_phash |= p_distance <= PHASH_THRESHOLD;

                #[cfg(feature = "visual-ai")]
                {
                    if !a.embedding.is_empty()
                        && !b.embedding.is_empty()
                        && (a.ai_signature ^ b.ai_signature).count_ones()
                            <= AI_SIGNATURE_CANDIDATE_DISTANCE
                    {
                        let similarity = cosine_similarity(&a.embedding, &b.embedding);
                        if best_ai_similarity.is_none_or(|best| similarity > best) {
                            best_ai_similarity = Some(similarity);
                        }
                        matched_ai |= similarity >= AI_COSINE_THRESHOLD;
                    }
                }
            }
        }

        let matched_by = [
            (matched_dhash, "dHash"),
            (matched_phash, "pHash"),
            (matched_ai, "AI"),
        ]
        .into_iter()
        .filter_map(|(matched, label)| matched.then_some(label.to_string()))
        .collect();
        let members = indices
            .into_iter()
            .map(|index| images[index].candidate.clone())
            .collect::<Vec<_>>();
        groups.push(VisualGroup {
            members,
            max_difference_distance,
            max_perceptual_distance,
            best_ai_similarity,
            matched_by,
        });
    }

    images.clear();
    groups.sort_by(|left, right| {
        right.members.iter().map(|member| member.size_bytes).sum::<u64>()
            .cmp(&left.members.iter().map(|member| member.size_bytes).sum::<u64>())
    });
    groups
}

/// Scans readable image sources in two stages. Cheap hashes are calculated
/// first; the larger MobileNet embedding is run only for borderline candidate
/// pairs. Android uses MediaStore descriptors and never uploads image bytes.
#[cfg(feature = "visual-ai")]
pub fn scan_sources_with_ai<R, F>(
    sources: &[VisualSource],
    limit: usize,
    mut open: F,
) -> Result<VisualScan, String>
where
    R: BufRead + Seek,
    F: FnMut(&VisualSource) -> Result<R, String>,
{
    let bounded = &sources[..sources.len().min(limit.clamp(1, MAX_SCAN_ITEMS))];
    let mut report = VisualScan {
        limit_reached: sources.len() > bounded.len(),
        ..VisualScan::default()
    };
    let mut images = Vec::new();

    for (source_index, source) in bounded.iter().enumerate() {
        if source.size_bytes == 0 || source.size_bytes > MAX_SOURCE_BYTES {
            report.skipped += 1;
            continue;
        }

        let dimensions = match open(source)
            .and_then(|reader| ImageReader::new(reader).with_guessed_format().map_err(|e| e.to_string()))
            .and_then(|reader| reader.into_dimensions().map_err(|e| e.to_string()))
        {
            Ok(dimensions) => dimensions,
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        if checked_dimensions(dimensions.0, dimensions.1).is_err() {
            report.skipped += 1;
            continue;
        }

        let decoded = match open(source)
            .and_then(|reader| ImageReader::new(reader).with_guessed_format().map_err(|e| e.to_string()))
            .and_then(|reader| reader.decode().map_err(|e| e.to_string()))
        {
            Ok(decoded) => decoded,
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        let (difference_hash, perceptual_hash) = image_hashes(&decoded);
        images.push(ScannedImage {
            candidate: VisualCandidate {
                id: source.id.clone(),
                name: source.name.clone(),
                path: source.path.clone(),
                size_bytes: source.size_bytes,
                difference_hash,
                perceptual_hash,
            },
            source_index,
            embedding: Vec::new(),
            ai_signature: 0,
        });
        report.scanned += 1;
    }

    // A pair must be close on at least one cheap 64-bit hash before expensive
    // model inference is scheduled. Strong matches are already reviewable from
    // the hashes; AI is reserved for borderline cases to avoid false positives.
    let mut need_embedding = vec![false; images.len()];
    for left in 0..images.len() {
        for right in (left + 1)..images.len() {
            let d = hamming_distance(
                images[left].candidate.difference_hash,
                images[right].candidate.difference_hash,
            );
            let p = hamming_distance(
                images[left].candidate.perceptual_hash,
                images[right].candidate.perceptual_hash,
            );
            let candidate = d <= AI_PREFILTER_HASH_DISTANCE || p <= AI_PREFILTER_HASH_DISTANCE;
            let already_strong = d <= DHASH_THRESHOLD || p <= PHASH_THRESHOLD;
            if candidate && !already_strong {
                need_embedding[left] = true;
                need_embedding[right] = true;
            }
        }
    }

    if need_embedding.iter().any(|needed| *needed) {
        // Load the pure-Rust model once for this scan and reuse the same
        // runtime for every borderline candidate. Do not reload per image.
        let model = VisualAiEngine::load()?;
        for (index, needed) in need_embedding.into_iter().enumerate() {
            if !needed { continue; }
            let source = &bounded[images[index].source_index];
            let decoded = open(source)
                .and_then(|reader| ImageReader::new(reader).with_guessed_format().map_err(|e| e.to_string()))
                .and_then(|reader| reader.decode().map_err(|e| e.to_string()))?;
            let embedding = model.embedding(&decoded.to_rgb8())?;
            images[index].ai_signature = ai_signature(&embedding);
            images[index].embedding = embedding;
        }
    }

    report.groups = build_groups(images);
    Ok(report)
}

/// Convenience wrapper for desktop folders. Android uses the source-reader
/// variant with MediaStore content URIs and Android's scoped file descriptors.
#[cfg(feature = "visual-ai")]
pub fn scan_paths_with_ai(paths: &[PathBuf], limit: usize) -> Result<VisualScan, String> {
    use std::fs::File;
    use std::io::BufReader;

    let sources = paths
        .iter()
        .map(|path| {
            let size_bytes = std::fs::metadata(path).map(|metadata| metadata.len()).unwrap_or(0);
            VisualSource {
                id: path.to_string_lossy().into_owned(),
                name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                path: path.clone(),
                size_bytes,
            }
        })
        .collect::<Vec<_>>();
    scan_sources_with_ai(&sources, limit, |source| {
        File::open(&source.path)
            .map(BufReader::new)
            .map_err(|error| error.to_string())
    })
}

/// Backwards-compatible dHash-only scanner, useful to lightweight callers that
/// deliberately do not compile the offline model feature.
pub fn scan_paths(paths: &[PathBuf], limit: usize, threshold: u32) -> VisualScan {
    let mut report = VisualScan {
        limit_reached: paths.len() > limit.min(MAX_SCAN_ITEMS),
        ..VisualScan::default()
    };
    let mut images = Vec::new();
    for (source_index, path) in paths.iter().take(limit.clamp(1, MAX_SCAN_ITEMS)).enumerate() {
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) if metadata.len() > 0 && metadata.len() <= MAX_SOURCE_BYTES => metadata,
            _ => { report.skipped += 1; continue; }
        };
        let dimensions = match ImageReader::open(path).and_then(|reader| reader.with_guessed_format()) {
            Ok(reader) => reader.into_dimensions().map_err(VisualError::Decode),
            Err(error) => Err(VisualError::Io(error)),
        };
        if !matches!(dimensions, Ok((width, height)) if checked_dimensions(width, height).is_ok()) {
            report.skipped += 1;
            continue;
        }
        let decoded = match ImageReader::open(path).and_then(|reader| reader.with_guessed_format()) {
            Ok(reader) => reader.decode().map_err(VisualError::Decode),
            Err(error) => Err(VisualError::Io(error)),
        };
        let decoded = match decoded {
            Ok(decoded) => decoded,
            Err(_) => { report.skipped += 1; continue; }
        };
        let (difference_hash, perceptual_hash) = image_hashes(&decoded);
        images.push(ScannedImage {
            candidate: VisualCandidate {
                id: path.to_string_lossy().into_owned(),
                name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                path: path.clone(),
                size_bytes: metadata.len(),
                difference_hash,
                perceptual_hash,
            },
            source_index,
            #[cfg(feature = "visual-ai")]
            embedding: Vec::new(),
            #[cfg(feature = "visual-ai")]
            ai_signature: 0,
        });
        report.scanned += 1;
    }

    let mut candidates = images.into_iter().map(|image| image.candidate).collect::<Vec<_>>();
    let threshold = threshold.min(16);
    let len = candidates.len();
    let mut parent: Vec<usize> = (0..len).collect();
    for left in 0..len {
        for right in (left + 1)..len {
            if hamming_distance(candidates[left].difference_hash, candidates[right].difference_hash) <= threshold {
                let a = root(&mut parent, left);
                let b = root(&mut parent, right);
                if a != b { parent[b] = a; }
            }
        }
    }
    let mut clusters = std::collections::BTreeMap::<usize, Vec<VisualCandidate>>::new();
    for (index, candidate) in candidates.drain(..).enumerate() {
        let cluster = root(&mut parent, index);
        clusters.entry(cluster).or_default().push(candidate);
    }
    report.groups = clusters
        .into_values()
        .filter(|members| members.len() > 1)
        .map(|members| {
            let mut max_difference_distance = 0;
            for left in 0..members.len() {
                for right in (left + 1)..members.len() {
                    max_difference_distance = max_difference_distance.max(hamming_distance(
                        members[left].difference_hash,
                        members[right].difference_hash,
                    ));
                }
            }
            VisualGroup {
                members,
                max_difference_distance,
                max_perceptual_distance: 0,
                best_ai_similarity: None,
                matched_by: vec!["dHash".to_string()],
            }
        })
        .collect();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_images_have_zero_hash_distance() {
        let image = GrayImage::from_fn(32, 32, |x, y| image::Luma([((x + y) % 256) as u8]));
        assert_eq!(hamming_distance(difference_hash(&image), difference_hash(&image)), 0);
        assert_eq!(hamming_distance(perceptual_hash(&image), perceptual_hash(&image)), 0);
    }

    #[test]
    fn perceptual_hash_is_stable_under_small_brightness_change() {
        let original = GrayImage::from_fn(64, 64, |x, y| {
            image::Luma([((x * 3 + y * 5) % 210) as u8])
        });
        let brightened = GrayImage::from_fn(64, 64, |x, y| {
            image::Luma([(((x * 3 + y * 5) % 210) + 35).min(255) as u8])
        });
        assert!(hamming_distance(perceptual_hash(&original), perceptual_hash(&brightened)) <= PHASH_THRESHOLD);
    }

    #[test]
    fn unrelated_extreme_hashes_do_not_cluster() {
        let left = 0u64;
        let right = u64::MAX;
        assert!(hamming_distance(left, right) > DHASH_THRESHOLD);
        assert!(hamming_distance(left, right) > PHASH_THRESHOLD);
    }

    #[test]
    fn cosine_similarity_handles_normalized_and_invalid_vectors() {
        assert!((cosine_similarity(&[1.0, 0.0], &[0.8, 0.6]) - 0.8).abs() < 0.0001);
        assert_eq!(cosine_similarity(&[1.0], &[0.0]), 0.0);
        assert_eq!(cosine_similarity(&[1.0, 0.0], &[1.0]), 0.0);
    }

    #[cfg(feature = "visual-ai")]
    #[test]
    fn bundled_model_executes_and_returns_normalized_embedding() {
        let engine = VisualAiEngine::load().expect("embedded MobileNet model should load");
        let sample = RgbImage::from_pixel(AI_INPUT_SIDE, AI_INPUT_SIDE, image::Rgb([120, 80, 40]));
        let embedding = engine.embedding(&sample).expect("embedded model should infer locally");
        assert_eq!(embedding.len(), AI_EMBEDDING_DIM);
        assert!(embedding.iter().all(|value| value.is_finite()));
        let norm = embedding.iter().map(|value| value * value).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 0.001);
        assert_eq!(ai_signature(&embedding), ai_signature(&embedding));
    }
}
