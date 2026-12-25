pub mod jpeg;
pub mod audio;
pub mod ooxml;
pub mod mp4;
pub mod mp4_stream;
pub mod mkv;
pub mod avi;
pub mod png;
pub mod gif;
pub mod webp;

use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind { Jpeg, Png, WebP, IsoBmff, Matroska, WebM, Avi, Audio, Ooxml, Gif }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanResult {
    pub kind: ContainerKind,
    pub removed_segments: usize,
    pub output_bytes: usize,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ContainerError {
    #[error("unsupported media container")]
    Unsupported,
    #[error("input is truncated or structurally invalid")]
    Invalid,
    #[error("no supported metadata was found")]
    NothingToClean,
    #[error("metadata-only rewrite would exceed safe parser limits")]
    LimitExceeded,
}

pub fn clean_metadata(input: &[u8], remove_content_credentials: bool) -> Result<(Vec<u8>, CleanResult), ContainerError> {
    if input.starts_with(b"ID3") || input.starts_with(b"fLaC") ||
        (input.len() >= 2 && input[0] == 0xFF && input[1] & 0xE0 == 0xE0) ||
        (input.len() >= 12 && &input[..4] == b"RIFF" && &input[8..12] == b"WAVE")
    {
        let (output, removed) = audio::strip(input)?;
        return finish(output, ContainerKind::Audio, removed);
    }
    if input.starts_with(b"PK\x03\x04") {
        let (output, removed) = ooxml::strip(input)?;
        return finish(output, ContainerKind::Ooxml, removed);
    }
    if input.starts_with(b"GIF87a") || input.starts_with(b"GIF89a") {
        let (output, removed) = gif::strip(input)?;
        return finish(output, ContainerKind::Gif, removed);
    }
    if input.starts_with(&[0xFF, 0xD8]) {
        let (output, removed) = jpeg::strip(input, remove_content_credentials)?;
        return finish(output, ContainerKind::Jpeg, removed);
    }
    if input.starts_with(b"\x89PNG\r\n\x1A\n") {
        let (output, removed) = png::strip(input, remove_content_credentials)?;
        return finish(output, ContainerKind::Png, removed);
    }
    if input.starts_with(b"RIFF") && input.get(8..12) == Some(&b"WEBP"[..]) {
        let (output, removed) = webp::strip(input, remove_content_credentials)?;
        return finish(output, ContainerKind::WebP, removed);
    }
    if mkv::sniff(input) {
        let (output, removed) = mkv::strip(input)?;
        let kind = if mkv::is_webm(input) { ContainerKind::WebM } else { ContainerKind::Matroska };
        return finish(output, kind, removed);
    }
    if avi::sniff(input) {
        let (output, removed) = avi::strip(input)?;
        return finish(output, ContainerKind::Avi, removed);
    }
    if mp4::is_supported_video(input) {
        let (output, removed) = mp4::strip(input, remove_content_credentials)?;
        return finish(output, ContainerKind::IsoBmff, removed);
    }
    Err(ContainerError::Unsupported)
}

fn finish(output: Vec<u8>, kind: ContainerKind, removed: usize) -> Result<(Vec<u8>, CleanResult), ContainerError> {
    if removed == 0 { return Err(ContainerError::NothingToClean); }
    let result = CleanResult { kind, removed_segments: removed, output_bytes: output.len() };
    Ok((output, result))
}
