//! Rust-native metadata removal for common audio containers.
//! Only recognized metadata blocks are removed; codec frames are preserved.

use super::ContainerError;

pub fn strip(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    if input.starts_with(b"ID3") || looks_like_mp3_frames(input) { return strip_mp3(input); }
    if input.starts_with(b"fLaC") { return strip_flac(input); }
    if input.len() >= 12 && &input[..4] == b"RIFF" && &input[8..12] == b"WAVE" {
        return strip_wav(input);
    }
    Err(ContainerError::Unsupported)
}

fn syncsafe(value: &[u8]) -> Result<usize, ContainerError> {
    if value.len() != 4 || value.iter().any(|byte| byte & 0x80 != 0) { return Err(ContainerError::Invalid); }
    Ok(((value[0] as usize) << 21) | ((value[1] as usize) << 14) | ((value[2] as usize) << 7) | value[3] as usize)
}

fn looks_like_mp3_frames(input: &[u8]) -> bool {
    input.len() >= 2 && input[0] == 0xFF && input[1] & 0xE0 == 0xE0
}

fn strip_mp3(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    let mut start = 0usize;
    let mut removed = 0usize;
    if input.starts_with(b"ID3") {
        if input.len() < 10 { return Err(ContainerError::Invalid); }
        let version = input[3];
        if !matches!(version, 2..=4) { return Err(ContainerError::Invalid); }
        let size = syncsafe(&input[6..10])?;
        let footer = version == 4 && input[5] & 0x10 != 0;
        start = 10usize.checked_add(size).and_then(|v| v.checked_add(if footer { 10 } else { 0 }))
            .filter(|end| *end <= input.len()).ok_or(ContainerError::Invalid)?;
        removed += 1;
    }
    let mut end = input.len();
    if end >= 128 && &input[end - 128..end - 125] == b"TAG" {
        end -= 128;
        removed += 1;
    }
    if removed == 0 { return Err(ContainerError::NothingToClean); }
    if start >= end { return Err(ContainerError::Invalid); }
    Ok((input[start..end].to_vec(), removed))
}

fn strip_flac(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    let mut pos = 4usize;
    let mut blocks: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut removed = 0usize;
    let mut last_seen = false;
    while !last_seen {
        if input.len().saturating_sub(pos) < 4 { return Err(ContainerError::Invalid); }
        let header = input[pos];
        last_seen = header & 0x80 != 0;
        let kind = header & 0x7f;
        let size = ((input[pos + 1] as usize) << 16) | ((input[pos + 2] as usize) << 8) | input[pos + 3] as usize;
        pos += 4;
        let end = pos.checked_add(size).filter(|end| *end <= input.len()).ok_or(ContainerError::Invalid)?;
        if kind == 4 {
            removed += 1; // VORBIS_COMMENT: free-form artist, title, date, software, etc.
        } else {
            blocks.push((kind, input[pos..end].to_vec()));
        }
        pos = end;
    }
    if removed == 0 { return Err(ContainerError::NothingToClean); }
    if blocks.is_empty() || blocks[0].0 != 0 { return Err(ContainerError::Invalid); }
    let mut output = b"fLaC".to_vec();
    for (index, (kind, data)) in blocks.iter().enumerate() {
        if data.len() > 0x00ff_ffff { return Err(ContainerError::LimitExceeded); }
        output.push(*kind | if index + 1 == blocks.len() { 0x80 } else { 0 });
        output.push(((data.len() >> 16) & 0xff) as u8);
        output.push(((data.len() >> 8) & 0xff) as u8);
        output.push((data.len() & 0xff) as u8);
        output.extend_from_slice(data);
    }
    output.extend_from_slice(&input[pos..]); // FLAC frame stream is preserved byte-for-byte.
    Ok((output, removed))
}

fn strip_wav(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    if input.len() < 12 { return Err(ContainerError::Invalid); }
    let mut pos = 12usize;
    let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut removed = 0usize;
    while pos < input.len() {
        if input.len() - pos < 8 { return Err(ContainerError::Invalid); }
        let kind: [u8; 4] = input[pos..pos + 4].try_into().map_err(|_| ContainerError::Invalid)?;
        let size = u32::from_le_bytes(input[pos + 4..pos + 8].try_into().map_err(|_| ContainerError::Invalid)?) as usize;
        let data_start = pos + 8;
        let data_end = data_start.checked_add(size).filter(|end| *end <= input.len()).ok_or(ContainerError::Invalid)?;
        let is_info = kind == *b"LIST" && input.get(data_start..data_start + 4) == Some(&b"INFO"[..]);
        let is_metadata = is_info || matches!(&kind, b"ID3 " | b"bext" | b"iXML" | b"axml" | b"cart");
        if is_metadata {
            removed += 1;
        } else {
            chunks.push((kind, input[data_start..data_end].to_vec()));
        }
        pos = data_end + (size & 1);
        if pos > input.len() { return Err(ContainerError::Invalid); }
    }
    if removed == 0 { return Err(ContainerError::NothingToClean); }
    let mut output = b"RIFF\0\0\0\0WAVE".to_vec();
    for (kind, data) in chunks {
        let length = u32::try_from(data.len()).map_err(|_| ContainerError::LimitExceeded)?;
        output.extend_from_slice(&kind);
        output.extend_from_slice(&length.to_le_bytes());
        output.extend_from_slice(&data);
        if data.len() & 1 != 0 { output.push(0); }
    }
    let riff_size = u32::try_from(output.len().saturating_sub(8)).map_err(|_| ContainerError::LimitExceeded)?;
    output[4..8].copy_from_slice(&riff_size.to_le_bytes());
    if !output.windows(4).any(|window| window == b"data") { return Err(ContainerError::Invalid); }
    Ok((output, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strips_id3v2_and_id3v1_while_preserving_mpeg_frames() {
        let mut input = vec![b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, 0];
        input.extend_from_slice(b"MP3FRAME");
        input.extend_from_slice(b"TAG");
        input.extend(std::iter::repeat_n(0u8, 125));
        let (output, removed) = strip(&input).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(output, b"MP3FRAME");
    }
    #[test]
    fn strips_flac_vorbis_comment_and_preserves_streaminfo_and_audio() {
        let mut input = b"fLaC".to_vec();
        input.extend_from_slice(&[0x00, 0, 0, 34]); // STREAMINFO block
        input.extend(std::iter::repeat_n(0u8, 34));
        let mut comment = Vec::new();
        comment.extend_from_slice(&3u32.to_le_bytes());
        comment.extend_from_slice(b"app");
        comment.extend_from_slice(&1u32.to_le_bytes());
        let field = b"ARTIST=User";
        comment.extend_from_slice(&(field.len() as u32).to_le_bytes());
        comment.extend_from_slice(field);
        input.extend_from_slice(&[0x84, 0, 0, comment.len() as u8]); // last VORBIS_COMMENT
        input.extend_from_slice(&comment);
        input.extend_from_slice(b"FRAME");
        let (output, removed) = strip(&input).unwrap();
        assert_eq!(removed, 1);
        assert!(output.ends_with(b"FRAME"));
        assert_eq!(output[4] & 0x80, 0x80);
        assert_eq!(&output[42..], b"FRAME");
    }
    #[test]
    fn rejects_truncated_audio_metadata() {
        assert_eq!(strip(b"ID3\x04\0\0\0\0").unwrap_err(), ContainerError::Invalid);
    }
}
