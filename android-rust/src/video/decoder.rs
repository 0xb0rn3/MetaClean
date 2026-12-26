//! Offline video decoding adapters and shared sample types.
//!
//! Android decodes MediaStore content URIs with the platform MediaMetadataRetriever.
//! Linux and Windows use a local FFmpeg/ffprobe installation. No video is uploaded.
use crate::dedup::DecodedFrame;

#[derive(Debug, Clone)]
pub struct DecodedVideo {
    pub duration_ms: u64,
    /// Android supplies the container rotation; FFmpeg auto-applies display rotation.
    pub rotation_degrees: u16,
    pub frames: Vec<DecodedFrame>,
}

pub const FRAME_WIDTH: u32 = 32;
pub const FRAME_HEIGHT: u32 = 32;
const FRAME_BYTES: usize = (FRAME_WIDTH * FRAME_HEIGHT) as usize;

/// Convert five packed 32x32 grayscale frames to the canonical five sample points.
pub fn frames_from_gray_bytes(bytes: &[u8]) -> Result<Vec<DecodedFrame>, String> {
    let expected = FRAME_BYTES * crate::dedup::FRAME_SAMPLE_POINTS.len();
    if bytes.len() != expected {
        return Err(format!(
            "Video decoder returned {} bytes; exactly {expected} are required for five frames.",
            bytes.len()
        ));
    }

    bytes
        .as_chunks::<FRAME_BYTES>()
        .0
        .iter()
        .zip(crate::dedup::FRAME_SAMPLE_POINTS)
        .map(|(pixels, position_percent)| {
            let image = image::GrayImage::from_raw(FRAME_WIDTH, FRAME_HEIGHT, pixels.to_vec())
                .ok_or_else(|| "A decoded video sample had invalid dimensions.".to_string())?;
            Ok(DecodedFrame { position_percent, pixels: image })
        })
        .collect()
}

#[cfg(all(feature = "desktop", not(target_os = "android")))]
mod ffmpeg {
    use std::fs::File;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    use super::{DecodedVideo, frames_from_gray_bytes};
    use crate::dedup::{self, MediaFingerprint};

    fn executable(env_key: &str, fallback: &str) -> PathBuf {
        std::env::var_os(env_key)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(fallback))
    }

    fn command_output(
        program: &Path,
        args: &[&std::ffi::OsStr],
        friendly_name: &str,
    ) -> Result<Output, String> {
        Command::new(program)
            .args(args)
            .output()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    format!(
                        "{friendly_name} was not found. Install FFmpeg (including ffprobe) or set {} to its executable path.",
                        if friendly_name == "FFmpeg" { "METACLEAN_FFMPEG" } else { "METACLEAN_FFPROBE" }
                    )
                } else {
                    format!("Could not start {friendly_name}: {error}")
                }
            })
    }

    fn probe_duration(path: &Path) -> Result<u64, String> {
        let ffprobe = executable("METACLEAN_FFPROBE", "ffprobe");
        let args = [
            std::ffi::OsStr::new("-v"),
            std::ffi::OsStr::new("error"),
            std::ffi::OsStr::new("-select_streams"),
            std::ffi::OsStr::new("v:0"),
            std::ffi::OsStr::new("-show_entries"),
            std::ffi::OsStr::new("format=duration:stream=duration"),
            std::ffi::OsStr::new("-of"),
            std::ffi::OsStr::new("json"),
            path.as_os_str(),
        ];
        let output = command_output(&ffprobe, &args, "FFprobe")?;
        if !output.status.success() {
            return Err(format!(
                "FFprobe could not read '{}': {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let value: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("FFprobe returned invalid video information: {error}"))?;
        let duration = value
            .pointer("/format/duration")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| value.parse::<f64>().ok())
            .or_else(|| {
                value.pointer("/streams/0/duration")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|value| value.parse::<f64>().ok())
            })
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| "The video has no readable duration or video stream.".to_string())?;
        let duration_ms = (duration * 1_000.0).round();
        if !duration_ms.is_finite() || duration_ms <= 0.0 || duration_ms > u64::MAX as f64 {
            return Err("The video duration is outside the supported range.".into());
        }
        Ok(duration_ms as u64)
    }

    /// Decode five presentation-time frames in one FFmpeg pass.
    ///
    /// FFmpeg applies display-matrix rotation by default. Frames are scaled and
    /// padded to 32x32 grayscale before crossing the process boundary.
    pub fn decode_video_path(path: &Path) -> Result<DecodedVideo, String> {
        if !path.is_file() {
            return Err(format!("Video '{}' is not a readable file.", path.display()));
        }
        let duration_ms = probe_duration(path)?;
        let duration_seconds = duration_ms as f64 / 1_000.0;
        let sample_rate = crate::dedup::FRAME_SAMPLE_POINTS.len() as f64 / duration_seconds;
        let start_time = duration_seconds * 0.10;
        let filter = format!(
            "setpts=PTS-STARTPTS-{start_time:.6}/TB,fps=fps={sample_rate:.12},scale=32:32:force_original_aspect_ratio=decrease,pad=32:32:(ow-iw)/2:(oh-ih)/2:black"
        );

        let ffmpeg = executable("METACLEAN_FFMPEG", "ffmpeg");
        let args = [
            std::ffi::OsStr::new("-hide_banner"),
            std::ffi::OsStr::new("-loglevel"),
            std::ffi::OsStr::new("error"),
            std::ffi::OsStr::new("-nostdin"),
            std::ffi::OsStr::new("-i"),
            path.as_os_str(),
            std::ffi::OsStr::new("-map"),
            std::ffi::OsStr::new("0:v:0"),
            std::ffi::OsStr::new("-vf"),
            std::ffi::OsStr::new(&filter),
            std::ffi::OsStr::new("-an"),
            std::ffi::OsStr::new("-sn"),
            std::ffi::OsStr::new("-dn"),
            std::ffi::OsStr::new("-frames:v"),
            std::ffi::OsStr::new("5"),
            std::ffi::OsStr::new("-vsync"),
            std::ffi::OsStr::new("0"),
            std::ffi::OsStr::new("-pix_fmt"),
            std::ffi::OsStr::new("gray"),
            std::ffi::OsStr::new("-f"),
            std::ffi::OsStr::new("rawvideo"),
            std::ffi::OsStr::new("pipe:1"),
        ];
        let output = command_output(&ffmpeg, &args, "FFmpeg")?;
        if !output.status.success() {
            return Err(format!(
                "FFmpeg could not decode '{}': {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let frames = frames_from_gray_bytes(&output.stdout)?;
        Ok(DecodedVideo {
            duration_ms,
            rotation_degrees: 0,
            frames,
        })
    }

    /// Decode, sample and fingerprint a desktop video without modifying it.
    pub fn fingerprint_video_path(path: &Path) -> Result<MediaFingerprint, String> {
        let decoded = decode_video_path(path)?;
        let mut file = File::open(path).map_err(|error| error.to_string())?;
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        let filename = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut fingerprint = dedup::fingerprint_reader(
            &mut file,
            dedup::FingerprintMetadata {
                path: path.to_string_lossy().into_owned(),
                filename,
                size_bytes: metadata.len(),
                container: "video".to_string(),
                duration_ms: Some(decoded.duration_ms),
                has_video: true,
                has_audio: false,
            },
        ).map_err(|error| error.to_string())?;
        fingerprint.frames = dedup::fingerprint_sampled_frames(
            &decoded.frames,
            decoded.rotation_degrees,
        ).ok_or_else(|| "FFmpeg returned incomplete video frame samples.".to_string())?;
        Ok(fingerprint)
    }
}

#[cfg(all(feature = "desktop", not(target_os = "android")))]
pub use ffmpeg::{decode_video_path, fingerprint_video_path};

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    #[test]
    fn ffmpeg_decoder_extracts_five_timed_samples_from_a_generated_clip() {
        use std::process::Command;

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("video-sample-test.mp4");
        let ffmpeg = std::env::var_os("METACLEAN_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
        let generated = Command::new(ffmpeg)
            .args([
                "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "testsrc=size=96x64:rate=10:duration=10",
                "-t", "10", "-c:v", "mpeg4", "-pix_fmt", "yuv420p", "-y",
            ])
            .arg(&source)
            .status()
            .expect("FFmpeg must be installed in the native CI test image");
        assert!(generated.success(), "FFmpeg failed to generate the decoder fixture");

        let decoded = decode_video_path(&source).unwrap();
        assert!((9_000..=11_000).contains(&decoded.duration_ms));
        assert_eq!(decoded.frames.len(), 5);
        assert_eq!(
            decoded.frames.iter().map(|frame| frame.position_percent).collect::<Vec<_>>(),
            [10, 30, 50, 70, 90]
        );
        assert!(decoded.frames.iter().all(|frame| frame.pixels.dimensions() == (32, 32)));
        assert!(decoded.frames.windows(2).any(|pair| pair[0].pixels != pair[1].pixels));
    }

    #[test]
    fn raw_video_samples_must_contain_exactly_five_complete_frames() {
        let bytes = vec![127u8; FRAME_BYTES * 5];
        let frames = frames_from_gray_bytes(&bytes).unwrap();
        assert_eq!(frames.len(), 5);
        assert_eq!(frames.iter().map(|frame| frame.position_percent).collect::<Vec<_>>(), [10, 30, 50, 70, 90]);
        assert!(frames_from_gray_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(frames_from_gray_bytes(&[]).is_err());
    }
}
