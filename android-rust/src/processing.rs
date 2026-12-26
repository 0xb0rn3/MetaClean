//! Shared file processing primitives used by the desktop and LAN adapters.
//!
//! The parser layer is intentionally format-specific. Unknown containers are
//! never rewritten. JPEG/PNG/WebP and identity-profile writers currently use a
//! bounded staged buffer; supported MP4/MOV files use a box-aware streaming
//! rewrite so their media payloads are copied in fixed-size chunks.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use memmap2::MmapOptions;

use crate::clean::{stage_bytes, CleanError, CleanOptions, ReplaceMode};
use crate::containers::ContainerError;
use crate::hash::{hex_digest, sha256_reader};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Maximum input size for formats whose current writers need a staged buffer.
/// Supported MP4/MOV rewrites bypass this ceiling and stream the media payload.
pub fn max_rewrite_bytes() -> u64 {
    std::env::var("METACLEAN_MAX_REWRITE_BYTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(512 * 1024 * 1024)
        .clamp(16 * 1024 * 1024, 2 * 1024 * 1024 * 1024)
}

#[derive(Debug, Clone)]
pub struct CleanSummary {
    pub source_sha256: String,
    pub output_sha256: String,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub removed_segments: usize,
    pub content_credentials_removed: bool,
    pub changed: bool,
    pub output_path: PathBuf,
    pub backup_path: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessingError {
    #[error("file system error: {0}")]
    Io(#[from] io::Error),
    #[error("Not cleaned — unsupported container")]
    UnsupportedContainer,
    #[error("unsupported or invalid media: {0}")]
    Container(#[from] ContainerError),
    #[error("cleaning failed: {0}")]
    Clean(String),
    #[error("metadata inspection failed: {0}")]
    Inspect(String),
    #[error("file is larger than the configured rewrite limit ({limit} bytes)")]
    TooLarge { limit: u64 },
    #[error("source changed while it was being processed")]
    SourceChanged,
    #[error("source must be a regular file, not a symbolic link")]
    UnsafeSource,
    #[error("destination already exists")]
    DestinationExists,
    #[error("cleaned output still contains removable metadata; original was left unchanged")]
    ResidualMetadata,
}

fn unique_neighbor(path: &Path, suffix: &str) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("media");
    path.with_file_name(format!(
        ".{name}.metaclean-{suffix}-{}-{sequence}",
        std::process::id()
    ))
}

fn source_digest(path: &Path) -> Result<(String, u64), ProcessingError> {
    let file = File::open(path)?;
    let digest = sha256_reader(file)?;
    Ok((hex_digest(&digest.sha256), digest.bytes_read))
}

fn mapped_source(path: &Path) -> Result<(File, memmap2::Mmap, u64), ProcessingError> {
    let file_type = fs::symlink_metadata(path)?;
    if !file_type.file_type().is_file() {
        return Err(ProcessingError::UnsafeSource);
    }
    let file = File::open(path)?;
    let bytes = file.metadata()?.len();
    if bytes == 0 {
        return Err(ProcessingError::Clean("source file is empty".into()));
    }
    let limit = max_rewrite_bytes();
    if bytes > limit {
        return Err(ProcessingError::TooLarge { limit });
    }
    if bytes > isize::MAX as u64 {
        return Err(ProcessingError::TooLarge { limit: isize::MAX as u64 });
    }
    // SAFETY: the mapping is read-only and the File stays alive for its lifetime.
    let map = unsafe { MmapOptions::new().map(&file)? };
    Ok((file, map, bytes))
}

fn verify_cleaned_bytes(bytes: &[u8], remove_content_credentials: bool) -> Result<(), ProcessingError> {
    let options = CleanOptions {
        remove_content_credentials,
        mode: ReplaceMode::SeparateCopy,
        delete_original_after_copy: false,
    };
    match stage_bytes(bytes, &options) {
        Err(CleanError::Container(ContainerError::NothingToClean)) => Ok(()),
        Ok(_) => Err(ProcessingError::ResidualMetadata),
        Err(CleanError::Container(ContainerError::Unsupported)) => {
            Err(ProcessingError::Inspect("cleaned output format is no longer recognized".into()))
        }
        Err(error) => Err(ProcessingError::Clean(error.to_string())),
    }
}

fn write_new_file(destination: &Path, bytes: &[u8]) -> Result<(), ProcessingError> {
    if destination.exists() {
        return Err(ProcessingError::DestinationExists);
    }
    let parent = destination.parent().ok_or_else(|| {
        ProcessingError::Clean("destination has no parent folder".into())
    })?;
    fs::create_dir_all(parent)?;
    let stage = unique_neighbor(destination, "stage");
    let result = (|| {
        let mut output = OpenOptions::new().write(true).create_new(true).open(&stage)?;
        output.write_all(bytes)?;
        output.sync_all()?;
        drop(output);

        // A hard-link publication is atomic and refuses to replace an existing
        // destination on both Linux and Windows. The staged file is in the same
        // directory, so it is guaranteed to be on the same filesystem.
        fs::hard_link(&stage, destination)?;
        fs::remove_file(&stage)?;
        let published = File::open(destination)?;
        published.sync_all()?;
        sync_parent(parent);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&stage);
    }
    result
}

fn sync_parent(parent: &Path) {
    #[cfg(unix)]
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    #[cfg(not(unix))]
    let _ = parent;
}

fn is_streamable_mp4(path: &Path) -> Result<bool, ProcessingError> {
    let file_type = fs::symlink_metadata(path)?;
    if !file_type.file_type().is_file() {
        return Err(ProcessingError::UnsafeSource);
    }
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < 16 {
        return Ok(false);
    }
    let probe_len = usize::try_from(len.min(4096))
        .map_err(|_| ProcessingError::Clean("invalid MP4 header length".into()))?;
    let mut probe = vec![0u8; probe_len];
    file.read_exact(&mut probe)?;
    Ok(crate::containers::mp4::is_supported_video(&probe))
}

/// Publish a staged file without replacing an existing destination.
fn publish_staged_file(stage: &Path, destination: &Path) -> Result<(), ProcessingError> {
    if destination.exists() {
        return Err(ProcessingError::DestinationExists);
    }
    let parent = destination.parent().ok_or_else(|| {
        ProcessingError::Clean("destination has no parent folder".into())
    })?;
    fs::hard_link(stage, destination)?;
    fs::remove_file(stage)?;
    let published = File::open(destination)?;
    published.sync_all()?;
    sync_parent(parent);
    Ok(())
}

/// MP4/MOV metadata is rewritten box-by-box using a bounded 64 KiB copy buffer.
/// The mdat payload is never materialized in memory, so files larger than the
/// image/container rewrite ceiling can still be cleaned and verified.
fn clean_mp4_to_copy_streaming(
    source: &Path,
    destination: &Path,
    remove_content_credentials: bool,
) -> Result<CleanSummary, ProcessingError> {
    if destination.exists() {
        return Err(ProcessingError::DestinationExists);
    }
    let (before_hash, source_bytes) = source_digest(source)?;
    let parent = destination.parent().ok_or_else(|| {
        ProcessingError::Clean("destination has no parent folder".into())
    })?;
    fs::create_dir_all(parent)?;
    let stage = unique_neighbor(destination, "stage");

    let result = (|| {
        let mut input = File::open(source)?;
        if input.metadata()?.len() != source_bytes {
            return Err(ProcessingError::SourceChanged);
        }

        let mut output = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&stage)?;
        let (written_bytes, removed_segments) =
            crate::containers::mp4_stream::strip_stream(
                &mut input,
                source_bytes,
                &mut output,
                remove_content_credentials,
            ).map_err(|error| match error {
                crate::containers::mp4_stream::StreamError::Unsupported(_) => ProcessingError::UnsupportedContainer,
                crate::containers::mp4_stream::StreamError::Container(ContainerError::Unsupported) => ProcessingError::UnsupportedContainer,
                other => ProcessingError::Clean(other.to_string()),
            })?;
        output.sync_all()?;
        drop(output);

        // Re-parse the completed temporary output. Any remaining removable
        // metadata rejects publication and leaves the source untouched.
        let mut verify_input = File::open(&stage)?;
        let mut verify_output = crate::containers::mp4_stream::NullSeekWriter::default();
        let (verified_bytes, residual_segments) =
            crate::containers::mp4_stream::strip_stream(
                &mut verify_input,
                written_bytes,
                &mut verify_output,
                remove_content_credentials,
            ).map_err(|error| ProcessingError::Inspect(error.to_string()))?;
        if verified_bytes != written_bytes || residual_segments != 0 {
            return Err(ProcessingError::ResidualMetadata);
        }

        let (after_hash, after_bytes) = source_digest(source)?;
        if before_hash != after_hash || source_bytes != after_bytes {
            return Err(ProcessingError::SourceChanged);
        }

        let staged_file = File::open(&stage)?;
        let staged_len = staged_file.metadata()?.len();
        if staged_len != written_bytes {
            return Err(ProcessingError::Clean("staged MP4 size did not match the streaming writer".into()));
        }
        let output_digest = sha256_reader(staged_file)?;
        let output_hash = hex_digest(&output_digest.sha256);

        if output_hash == before_hash {
            fs::remove_file(&stage)?;
            return Ok(CleanSummary {
                source_sha256: before_hash.clone(),
                output_sha256: output_hash,
                source_bytes,
                output_bytes: written_bytes,
                removed_segments: 0,
                content_credentials_removed: remove_content_credentials,
                changed: false,
                output_path: source.to_path_buf(),
                backup_path: None,
            });
        }

        publish_staged_file(&stage, destination)?;

        Ok(CleanSummary {
            source_sha256: before_hash,
            output_sha256: output_hash,
            source_bytes,
            output_bytes: written_bytes,
            removed_segments,
            content_credentials_removed: remove_content_credentials,
            changed: removed_segments > 0,
            output_path: destination.to_path_buf(),
            backup_path: None,
        })
    })();

    if result.is_err() {
        let _ = fs::remove_file(&stage);
    }
    result
}

/// Create a verified cleaned copy. The source is never modified.
/// If no removable metadata exists, an exact verified copy is still produced.
pub fn clean_to_copy(
    source: &Path,
    destination: &Path,
    remove_content_credentials: bool,
) -> Result<CleanSummary, ProcessingError> {
    if destination.exists() {
        return Err(ProcessingError::DestinationExists);
    }
    if is_streamable_mp4(source)? {
        return clean_mp4_to_copy_streaming(source, destination, remove_content_credentials);
    }
    let (before_hash, source_bytes) = source_digest(source)?;
    let (_source_file, mapped, mapped_bytes) = mapped_source(source)?;
    if mapped_bytes != source_bytes {
        return Err(ProcessingError::SourceChanged);
    }

    let options = CleanOptions {
        remove_content_credentials,
        mode: ReplaceMode::SeparateCopy,
        delete_original_after_copy: false,
    };
    let staged = stage_bytes(&mapped, &options);
    let (output, removed_segments, changed) = match staged {
        Ok((output, result)) => {
            verify_cleaned_bytes(&output, remove_content_credentials)?;
            (output, result.removed_segments, true)
        }
        Err(CleanError::Container(ContainerError::NothingToClean)) => {
            (mapped.to_vec(), 0, false)
        }
        Err(CleanError::Container(ContainerError::Unsupported)) => return Err(ProcessingError::UnsupportedContainer),
        Err(error) => return Err(ProcessingError::Clean(error.to_string())),
    };

    let (after_hash, after_bytes) = source_digest(source)?;
    if before_hash != after_hash || source_bytes != after_bytes {
        return Err(ProcessingError::SourceChanged);
    }
    let output_digest = sha256_reader(io::Cursor::new(&output))?;
    let output_hash = hex_digest(&output_digest.sha256);
    if output_hash == before_hash {
        return Ok(CleanSummary {
            source_sha256: before_hash,
            output_sha256: output_hash,
            source_bytes,
            output_bytes: source_bytes,
            removed_segments: 0,
            content_credentials_removed: remove_content_credentials,
            changed: false,
            output_path: source.to_path_buf(),
            backup_path: None,
        });
    }
    write_new_file(destination, &output)?;

    Ok(CleanSummary {
        source_sha256: before_hash,
        output_sha256: output_hash,
        source_bytes,
        output_bytes: output.len() as u64,
        removed_segments,
        content_credentials_removed: remove_content_credentials,
        changed,
        output_path: destination.to_path_buf(),
        backup_path: None,
    })
}

/// Create a copy using a saved metadata identity profile. Only supported still
/// image containers can currently receive custom EXIF identity tags.
pub fn clean_to_copy_with_profile(
    source: &Path,
    destination: &Path,
    profile: &crate::identity::IdentityProfile,
    remove_content_credentials: bool,
) -> Result<CleanSummary, ProcessingError> {
    if destination.exists() {
        return Err(ProcessingError::DestinationExists);
    }
    let (before_hash, source_bytes) = source_digest(source)?;
    let (_source_file, mapped, mapped_bytes) = mapped_source(source)?;
    if mapped_bytes != source_bytes {
        return Err(ProcessingError::SourceChanged);
    }

    let original_report = crate::metadata::inspect(&mapped)
        .map_err(|error| ProcessingError::Inspect(format!("{error:?}")))?;
    let output = crate::identity::rewrite_image(
        &mapped,
        profile,
        remove_content_credentials,
        &before_hash,
    ).map_err(|error| ProcessingError::Clean(error.to_string()))?;

    let (after_hash, after_bytes) = source_digest(source)?;
    if before_hash != after_hash || source_bytes != after_bytes {
        return Err(ProcessingError::SourceChanged);
    }
    let output_digest = sha256_reader(io::Cursor::new(&output))?;
    let output_hash = hex_digest(&output_digest.sha256);
    if output_hash == before_hash {
        return Ok(CleanSummary {
            source_sha256: before_hash,
            output_sha256: output_hash,
            source_bytes,
            output_bytes: source_bytes,
            removed_segments: 0,
            content_credentials_removed: remove_content_credentials,
            changed: false,
            output_path: source.to_path_buf(),
            backup_path: None,
        });
    }
    write_new_file(destination, &output)?;

    let output_report = crate::metadata::inspect(&output)
        .map_err(|error| ProcessingError::Inspect(format!("{error:?}")))?;
    Ok(CleanSummary {
        source_sha256: before_hash,
        output_sha256: output_hash,
        source_bytes,
        output_bytes: output.len() as u64,
        removed_segments: original_report.findings.len().saturating_sub(output_report.findings.len()),
        content_credentials_removed: remove_content_credentials,
        changed: output.as_slice() != &mapped[..],
        output_path: destination.to_path_buf(),
        backup_path: None,
    })
}

/// Verified in-place replacement with a retained recovery copy.
/// On Windows the original is moved to the backup before the staged file is
/// moved into place; a failed second rename rolls the original back.
pub fn clean_and_replace(
    source: &Path,
    remove_content_credentials: bool,
) -> Result<CleanSummary, ProcessingError> {
    let stage = unique_neighbor(source, "verified");
    let mut summary = clean_to_copy(source, &stage, remove_content_credentials)?;
    if !summary.changed {
        fs::remove_file(&stage)?;
        summary.output_path = source.to_path_buf();
        return Ok(summary);
    }

    let (current_hash, current_bytes) = source_digest(source)?;
    if current_hash != summary.source_sha256 || current_bytes != summary.source_bytes {
        let _ = fs::remove_file(&stage);
        return Err(ProcessingError::SourceChanged);
    }

    let file_name = source.file_name().and_then(|name| name.to_str()).unwrap_or("media");
    let standard_backup = source.with_file_name(format!("{file_name}.metaclean.bak"));
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let backup = if !standard_backup.exists() {
        standard_backup
    } else {
        source.with_file_name(format!("{file_name}.metaclean-{stamp}.bak"))
    };

    let replace_result = replace_with_backup(source, &stage, &backup);
    if let Err(error) = replace_result {
        let _ = fs::remove_file(&stage);
        return Err(error);
    }
    summary.output_path = source.to_path_buf();
    summary.backup_path = Some(backup);
    Ok(summary)
}

#[cfg(not(windows))]
fn replace_with_backup(source: &Path, stage: &Path, backup: &Path) -> Result<(), ProcessingError> {
    // create_new prevents overwriting a prior recovery backup.
    let mut backup_file = OpenOptions::new().write(true).create_new(true).open(backup)?;
    let mut original = File::open(source)?;
    io::copy(&mut original, &mut backup_file)?;
    backup_file.sync_all()?;
    drop(backup_file);

    if let Err(error) = fs::rename(stage, source) {
        // Keep the recovery copy even on failure; never delete the last safe copy.
        return Err(ProcessingError::Clean(format!(
            "replacement failed ({error}); original is retained at {}",
            backup.display()
        )));
    }
    if let Some(parent) = source.parent() {
        sync_parent(parent);
    }
    Ok(())
}

#[cfg(windows)]
fn replace_with_backup(source: &Path, stage: &Path, backup: &Path) -> Result<(), ProcessingError> {
    if backup.exists() {
        return Err(ProcessingError::DestinationExists);
    }
    fs::rename(source, backup)?;
    match fs::rename(stage, source) {
        Ok(()) => Ok(()),
        Err(error) => {
            let rollback = fs::rename(backup, source);
            if let Err(rollback_error) = rollback {
                return Err(ProcessingError::Clean(format!(
                    "replacement failed ({error}); restoring the backup also failed ({rollback_error}). The original is preserved at {}",
                    backup.display()
                )));
            }
            Err(ProcessingError::Io(error))
        }
    }
}

/// Verified in-place replacement using an explicit metadata identity profile.
/// A recovery copy is retained before the new bytes are published.
pub fn clean_and_replace_with_profile(
    source: &Path,
    profile: &crate::identity::IdentityProfile,
    remove_content_credentials: bool,
) -> Result<CleanSummary, ProcessingError> {
    let stage = unique_neighbor(source, "verified");
    let mut summary = clean_to_copy_with_profile(
        source,
        &stage,
        profile,
        remove_content_credentials,
    )?;
    if !summary.changed {
        fs::remove_file(&stage)?;
        summary.output_path = source.to_path_buf();
        return Ok(summary);
    }

    let (current_hash, current_bytes) = source_digest(source)?;
    if current_hash != summary.source_sha256 || current_bytes != summary.source_bytes {
        let _ = fs::remove_file(&stage);
        return Err(ProcessingError::SourceChanged);
    }

    let file_name = source.file_name().and_then(|name| name.to_str()).unwrap_or("media");
    let standard_backup = source.with_file_name(format!("{file_name}.metaclean.bak"));
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let backup = if !standard_backup.exists() {
        standard_backup
    } else {
        source.with_file_name(format!("{file_name}.metaclean-{stamp}.bak"))
    };

    if let Err(error) = replace_with_backup(source, &stage, &backup) {
        let _ = fs::remove_file(&stage);
        return Err(error);
    }
    summary.output_path = source.to_path_buf();
    summary.backup_path = Some(backup);
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_stage_names_do_not_collide() {
        let path = Path::new("photo.jpg");
        assert_ne!(unique_neighbor(path, "stage"), unique_neighbor(path, "stage"));
    }

    #[test]
    fn rewrite_limit_has_a_safe_floor_and_ceiling() {
        assert!(max_rewrite_bytes() >= 16 * 1024 * 1024);
        assert!(max_rewrite_bytes() <= 2 * 1024 * 1024 * 1024);
    }
}
