pub mod avi;
pub mod mkv;
pub mod mp4;

/// Container identified from bytes at the start of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoContainer { IsoBmff, Matroska, WebM, Avi }

/// Detect supported video containers using their magic bytes, not a suffix.
pub fn sniff_container(bytes: &[u8]) -> Option<VideoContainer> {
    if mp4::sniff(bytes) { return Some(VideoContainer::IsoBmff); }
    if mkv::sniff(bytes) { return Some(mkv::container_kind(bytes)); }
    if avi::sniff(bytes) { return Some(VideoContainer::Avi); }
    None
}
