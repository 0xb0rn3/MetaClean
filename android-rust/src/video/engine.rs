//! Shared container-aware video processing implementation.
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::media::MediaKind;
use crate::media_engine::{Container, EngineError, Fingerprint, MediaEngine, MediaInfo, SanitizeReport, SanitizeStatus};

static STAGE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const MEMORY_LIMIT: u64 = 512 * 1024 * 1024;

/// Shared video engine. All detection is based on file signatures.
#[derive(Debug, Clone, Copy, Default)]
pub struct VideoEngine;

fn probe_bytes(path: &Path) -> Result<(Vec<u8>, u64), EngineError> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut bytes = vec![0; usize::try_from(size.min(4096)).map_err(|_| EngineError::Invalid("invalid media size".into()))?];
    file.read_exact(&mut bytes)?;
    Ok((bytes, size))
}

fn container_from_bytes(bytes: &[u8]) -> Option<Container> {
    if crate::containers::mp4::is_supported_video(bytes) {
        Some(Container::IsoBmff)
    } else if crate::containers::mkv::sniff(bytes) {
        Some(if crate::containers::mkv::is_webm(bytes) { Container::WebM } else { Container::Matroska })
    } else if crate::containers::avi::sniff(bytes) {
        Some(Container::Avi)
    } else {
        None
    }
}

fn stage_path(output: &Path) -> PathBuf {
    let serial = STAGE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = output.file_name().and_then(|value| value.to_str()).unwrap_or("video");
    output.with_file_name(format!(".{name}.metaclean-{}-{serial}.stage", std::process::id()))
}

fn publish_stage(stage: &Path, output: &Path) -> Result<(), EngineError> {
    if output.exists() { return Err(EngineError::Unavailable("destination already exists".into())); }
    let parent = output.parent().ok_or_else(|| EngineError::Invalid("destination has no parent directory".into()))?;
    fs::create_dir_all(parent)?;
    fs::hard_link(stage, output)?;
    fs::remove_file(stage)?;
    if let Ok(directory) = File::open(parent) { let _ = directory.sync_all(); }
    Ok(())
}

fn make_report(container: Container, status: SanitizeStatus, removed: usize) -> SanitizeReport {
    let description = match &container {
        Container::IsoBmff => "ISO BMFF metadata atoms",
        Container::Matroska | Container::WebM => "Matroska Tags / Info date fields",
        Container::Avi => "RIFF LIST INFO chunks",
        Container::Unknown(_) => "container metadata",
    };
    SanitizeReport {
        container,
        removed_boxes: (0..removed).map(|_| description.to_string()).collect(),
        status,
        warnings: Vec::new(),
    }
}

impl VideoEngine {
    /// Sanitize using the explicit Content Credentials preference.
    pub fn sanitize_with_content_credentials(
        &self, input: &Path, output: &Path, remove_content_credentials: bool,
    ) -> Result<SanitizeReport, EngineError> {
        if input == output { return Err(EngineError::Unavailable("input and output must be different paths".into())); }
        if output.exists() { return Err(EngineError::Unavailable("destination already exists".into())); }
        let (header, size) = probe_bytes(input)?;
        let Some(container) = container_from_bytes(&header) else {
            return Ok(make_report(
                Container::Unknown("unknown".into()),
                SanitizeStatus::Unsupported { reason: "Not cleaned — unsupported container".into() }, 0,
            ));
        };

        if container == Container::IsoBmff {
            return self.sanitize_mp4(input, output, size, remove_content_credentials);
        }
        if size > MEMORY_LIMIT {
            return Ok(make_report(container, SanitizeStatus::Unsupported {
                reason: "Not cleaned — unsupported container (container exceeds the safe in-memory rewrite limit)".into(),
            }, 0));
        }

        let bytes = fs::read(input)?;
        let rewrite = match container {
            Container::Matroska | Container::WebM => crate::containers::mkv::strip(&bytes),
            Container::Avi => crate::containers::avi::strip(&bytes),
            _ => unreachable!("ISO BMFF uses the streaming path"),
        };
        let (cleaned, removed) = match rewrite {
            Ok(result) => result,
            Err(crate::containers::ContainerError::Unsupported) => {
                return Ok(make_report(container, SanitizeStatus::Unsupported {
                    reason: "Not cleaned — unsupported container".into(),
                }, 0));
            }
            Err(error) => return Ok(make_report(container, SanitizeStatus::Failed { reason: error.to_string() }, 0)),
        };
        if removed == 0 { return Ok(make_report(container, SanitizeStatus::AlreadyClean, 0)); }

        let stage = stage_path(output);
        let write_result = (|| -> Result<(), EngineError> {
            let parent = output.parent().ok_or_else(|| EngineError::Invalid("destination has no parent directory".into()))?;
            fs::create_dir_all(parent)?;
            let mut staged = OpenOptions::new().write(true).create_new(true).open(&stage)?;
            use std::io::Write as _;
            staged.write_all(&cleaned)?;
            staged.sync_all()?;
            drop(staged);
            let verify = fs::read(&stage)?;
            let remaining = match container {
                Container::Matroska | Container::WebM => crate::containers::mkv::strip(&verify).map(|value| value.1),
                Container::Avi => crate::containers::avi::strip(&verify).map(|value| value.1),
                _ => unreachable!(),
            };
            match remaining {
                Ok(0) => publish_stage(&stage, output),
                Ok(_) => Err(EngineError::Invalid("metadata remained after output verification".into())),
                Err(error) => Err(EngineError::Invalid(error.to_string())),
            }
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_file(&stage);
            return Ok(make_report(container, SanitizeStatus::Failed { reason: error.to_string() }, 0));
        }
        Ok(make_report(container, SanitizeStatus::Cleaned, removed))
    }

    fn sanitize_mp4(
        &self, input: &Path, output: &Path, size: u64, remove_content_credentials: bool,
    ) -> Result<SanitizeReport, EngineError> {
        let parent = output.parent().ok_or_else(|| EngineError::Invalid("destination has no parent directory".into()))?;
        fs::create_dir_all(parent)?;
        let stage = stage_path(output);
        let result = (|| -> Result<(u64, usize), crate::containers::mp4_stream::StreamError> {
            let mut source = File::open(input).map_err(crate::containers::mp4_stream::StreamError::Io)?;
            let mut staged = OpenOptions::new().read(true).write(true).create_new(true).open(&stage)
                .map_err(crate::containers::mp4_stream::StreamError::Io)?;
            let rewritten = crate::containers::mp4_stream::strip_stream(
                &mut source, size, &mut staged, remove_content_credentials,
            )?;
            staged.sync_all().map_err(crate::containers::mp4_stream::StreamError::Io)?;
            drop(staged);
            let mut verify = File::open(&stage).map_err(crate::containers::mp4_stream::StreamError::Io)?;
            let mut sink = crate::containers::mp4_stream::NullSeekWriter::default();
            let remaining = crate::containers::mp4_stream::strip_stream(
                &mut verify, rewritten.0, &mut sink, remove_content_credentials,
            )?;
            if remaining.0 != rewritten.0 || remaining.1 != 0 {
                return Err(crate::containers::mp4_stream::StreamError::Container(crate::containers::ContainerError::Invalid));
            }
            Ok(rewritten)
        })();

        match result {
            Ok((_bytes, 0)) => {
                let _ = fs::remove_file(&stage);
                Ok(make_report(Container::IsoBmff, SanitizeStatus::AlreadyClean, 0))
            }
            Ok((_bytes, removed)) => {
                publish_stage(&stage, output)?;
                Ok(make_report(Container::IsoBmff, SanitizeStatus::Cleaned, removed))
            }
            Err(crate::containers::mp4_stream::StreamError::Unsupported(reason)) => {
                let _ = fs::remove_file(&stage);
                Ok(make_report(Container::IsoBmff, SanitizeStatus::Unsupported {
                    reason: format!("Not cleaned — unsupported container: {reason}"),
                }, 0))
            }
            Err(crate::containers::mp4_stream::StreamError::Container(crate::containers::ContainerError::Unsupported)) => {
                let _ = fs::remove_file(&stage);
                Ok(make_report(Container::IsoBmff, SanitizeStatus::Unsupported {
                    reason: "Not cleaned — unsupported container".into(),
                }, 0))
            }
            Err(error) => {
                let _ = fs::remove_file(&stage);
                Ok(make_report(Container::IsoBmff, SanitizeStatus::Failed { reason: error.to_string() }, 0))
            }
        }
    }
}

impl MediaEngine for VideoEngine {
    fn sniff(&self, bytes: &[u8]) -> Option<MediaKind> {
        crate::video::sniff_container(bytes).map(|_| MediaKind::Video)
    }

    fn probe(&self, path: &Path) -> Result<MediaInfo, EngineError> {
        let (bytes, size_bytes) = probe_bytes(path)?;
        let container = container_from_bytes(&bytes)
            .ok_or_else(|| EngineError::Unavailable("Not cleaned — unsupported container".into()))?;
        Ok(MediaInfo { kind: MediaKind::Video, container, size_bytes, duration_seconds: None })
    }

    fn sanitize(&self, input: &Path, output: &Path) -> Result<SanitizeReport, EngineError> {
        self.sanitize_with_content_credentials(input, output, false)
    }

    fn fingerprint(&self, path: &Path) -> Result<Fingerprint, EngineError> {
        let info = self.probe(path)?;
        let name = match info.container {
            Container::IsoBmff => "isobmff",
            Container::Matroska => "matroska",
            Container::WebM => "webm",
            Container::Avi => "avi",
            Container::Unknown(_) => "unknown",
        };
        let value = crate::dedup::fingerprint_file(path, name, None, true, false)?;
        let digest_bytes = (0..32).map(|index| u8::from_str_radix(&value.blake3[index * 2..index * 2 + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| EngineError::Invalid(error.to_string()))?;
        let digest: [u8; 32] = digest_bytes.try_into()
            .map_err(|_| EngineError::Invalid("BLAKE3 digest has an invalid length".into()))?;
        Ok(Fingerprint { digest, size_bytes: value.size_bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_container_is_never_reported_cleaned() {
        let root = std::env::temp_dir().join(format!("metaclean-video-engine-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let input = root.join("misleading.mp4");
        let output = root.join("cleaned.mp4");
        fs::write(&input, b"not an mp4").unwrap();
        let result = VideoEngine.sanitize(&input, &output).unwrap();
        assert!(matches!(result.status, SanitizeStatus::Unsupported { .. }));
        assert!(!output.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sniffs_mp4_by_signature() {
        let ftyp = [0,0,0,16,b'f',b't',b'y',b'p',b'i',b's',b'o',b'm',0,0,0,0];
        assert_eq!(VideoEngine.sniff(&ftyp), Some(MediaKind::Video));
    }
}
