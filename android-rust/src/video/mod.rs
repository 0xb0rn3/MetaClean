pub use crate::containers::{avi, mkv, mp4};

/// Video container identified from magic bytes rather than the filename.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoContainer { IsoBmff, Matroska, WebM, Avi }

/// Detect supported video containers from their signatures.
pub fn sniff_container(bytes: &[u8]) -> Option<VideoContainer> {
    if mp4::is_supported_video(bytes) { return Some(VideoContainer::IsoBmff); }
    if mkv::sniff(bytes) {
        return Some(if mkv::is_webm(bytes) { VideoContainer::WebM } else { VideoContainer::Matroska });
    }
    if avi::sniff(bytes) { return Some(VideoContainer::Avi); }
    None
}

pub mod decoder;
pub mod engine;
pub use engine::VideoEngine;
