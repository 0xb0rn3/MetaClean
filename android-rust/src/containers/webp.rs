use super::ContainerError;

pub fn strip(input: &[u8], remove_content_credentials: bool) -> Result<(Vec<u8>, usize), ContainerError> {
    if input.len() < 12 || &input[..4] != b"RIFF" || &input[8..12] != b"WEBP" { return Err(ContainerError::Invalid); }
    let declared = u32::from_le_bytes(input[4..8].try_into().map_err(|_| ContainerError::Invalid)?) as usize;
    if declared.checked_add(8) != Some(input.len()) { return Err(ContainerError::Invalid); }

    let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut pos = 12usize;
    let mut removed = 0usize;
    while pos < input.len() {
        if input.len() - pos < 8 { return Err(ContainerError::Invalid); }
        let kind: [u8; 4] = input[pos..pos + 4].try_into().map_err(|_| ContainerError::Invalid)?;
        let size = u32::from_le_bytes(input[pos + 4..pos + 8].try_into().map_err(|_| ContainerError::Invalid)?) as usize;
        let data_start = pos + 8;
        let data_end = data_start.checked_add(size).ok_or(ContainerError::LimitExceeded)?;
        let padded_end = data_end.checked_add(size & 1).ok_or(ContainerError::LimitExceeded)?;
        if padded_end > input.len() { return Err(ContainerError::Invalid); }
        let metadata = kind == *b"EXIF" || kind == *b"XMP " || kind == *b"IPTC";
        let provenance = kind == *b"C2PA" || kind == *b"JUMB" || kind == *b"JUMBF";
        if metadata || (remove_content_credentials && provenance) {
            removed += 1;
        } else {
            chunks.push((kind, input[data_start..data_end].to_vec()));
        }
        pos = padded_end;
    }

    let mut output = Vec::with_capacity(input.len());
    output.extend_from_slice(b"RIFF");
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(b"WEBP");

    for (kind, mut data) in chunks {
        if kind == *b"VP8X" {
            if data.len() < 10 { return Err(ContainerError::Invalid); }
            data[0] &= !0x0C;
        }
        output.extend_from_slice(&kind);
        output.extend_from_slice(&(data.len() as u32).to_le_bytes());
        output.extend_from_slice(&data);
        if data.len() & 1 != 0 { output.push(0); }
    }
    let riff_size = u32::try_from(output.len().checked_sub(8).ok_or(ContainerError::Invalid)?)
        .map_err(|_| ContainerError::LimitExceeded)?;
    output[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok((output, removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(kind);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() & 1 != 0 { out.push(0); }
        out
    }

    fn riff(chunks: Vec<Vec<u8>>) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
        for c in chunks { out.extend(c); }
        let size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&size.to_le_bytes());
        out
    }

    #[test]
    fn strips_exif_and_xmp_preserves_image_and_updates_flags() {
        let mut vp8x = vec![0x0C];
        vp8x.extend_from_slice(&[0; 9]);
        let input = riff(vec![
            chunk(b"VP8X", &vp8x),
            chunk(b"EXIF", b"camera"),
            chunk(b"XMP ", b"prompt"),
            chunk(b"VP8 ", b"image-data"),
        ]);
        let (out, removed) = strip(&input, false).unwrap();
        assert_eq!(removed, 2);
        assert!(!out.windows(4).any(|w| w == b"EXIF"));
        assert!(!out.windows(4).any(|w| w == b"XMP "));
        assert!(out.windows(9).any(|w| w == b"image-data"));
        assert_eq!(out[20] & 0x0C, 0);
    }
}
