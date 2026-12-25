//! Shared contract for safe, container-aware media operations.
use std::path::Path;

use thiserror::Error;

use crate::media::MediaKind;

/// A container identified from its magic bytes, never from its filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    IsoBmff,
    Matroska,
    WebM,
    Avi,
    Unknown(String),
}

/// Facts discovered while probing a media file.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfo {
    pub kind: MediaKind,
    pub container: Container,
    pub size_bytes: u64,
    pub duration_seconds: Option<f64>,
}

/// Content fingerprint produced by a media engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub digest: [u8; 32],
    pub size_bytes: u64,
}

/// The result of a sanitizer. Only the Cleaned state means bytes were actually removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SanitizeStatus {
    Cleaned,
    AlreadyClean,
    Unsupported { reason: String },
    Failed { reason: String },
}

/// Auditable details for a single sanitation attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizeReport {
    pub container: Container,
    pub removed_boxes: Vec<String>,
    pub status: SanitizeStatus,
    pub warnings: Vec<String>,
}

/// I/O or parsing failure while using a media engine.
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("media I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid media structure: {0}")]
    Invalid(String),
    #[error("media engine unavailable: {0}")]
    Unavailable(String),
}

/// Common contract for the shared Rust media engines.
///
/// Implementations must sniff file content, not rely on file extensions. A
/// sanitizer must never return Cleaned unless it has removed the reported
/// metadata and verified the staged output.
pub trait MediaEngine {
    fn sniff(&self, bytes: &[u8]) -> Option<MediaKind>;
    fn probe(&self, path: &Path) -> Result<MediaInfo, EngineError>;
    fn sanitize(&self, input: &Path, output: &Path) -> Result<SanitizeReport, EngineError>;
    fn fingerprint(&self, path: &Path) -> Result<Fingerprint, EngineError>;
}
