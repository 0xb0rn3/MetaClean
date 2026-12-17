use super::ContainerError;

/// Removes EXIF/XMP (APP1), Photoshop/IPTC (APP13) and comments.
/// APP11 C2PA is removed only after the separate provenance-removal choice.
/// JFIF, ICC and image scan bytes are copied without re-encoding.
pub fn strip(input: &[u8], remove_content_credentials: bool) -> Result<(Vec<u8>, usize), ContainerError> {
    if input.len() < 4 || input[..2] != [0xFF, 0xD8] { return Err(ContainerError::Invalid); }
    let mut output = Vec::with_capacity(input.len());
    output.extend_from_slice(&input[..2]);
    let mut pos = 2usize;
    let mut removed = 0usize;

    while pos < input.len() {
        if input[pos] != 0xFF { return Err(ContainerError::Invalid); }
        while pos < input.len() && input[pos] == 0xFF { pos += 1; }
        let marker = *input.get(pos).ok_or(ContainerError::Invalid)?;
        pos += 1;

        if marker == 0xD9 {
            output.extend_from_slice(&input[pos - 2..]);
            break;
        }
        if marker == 0xDA {
            let len = read_u16(input, pos)?;
            let end = pos.checked_add(len as usize).ok_or(ContainerError::LimitExceeded)?;
            if len < 2 || end > input.len() { return Err(ContainerError::Invalid); }
            output.extend_from_slice(&input[pos - 2..]);
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            output.extend_from_slice(&input[pos - 2..pos]);
            continue;
        }

        let len = read_u16(input, pos)?;
        if len < 2 { return Err(ContainerError::Invalid); }
        let end = pos.checked_add(len as usize).ok_or(ContainerError::LimitExceeded)?;
        if end > input.len() { return Err(ContainerError::Invalid); }
        let is_jumbf_app11 = marker == 0xEB && input[pos..end].windows(4).any(|w| w.eq_ignore_ascii_case(b"jumb"));
        let drop_segment = marker == 0xE1 || marker == 0xED || marker == 0xFE
            || (remove_content_credentials && is_jumbf_app11);
        if drop_segment { removed += 1; }
        else { output.extend_from_slice(&input[pos - 2..end]); }
        pos = end;
    }

    if pos >= input.len() && output.len() == 2 { return Err(ContainerError::Invalid); }
    Ok((output, removed))
}

fn read_u16(data: &[u8], pos: usize) -> Result<u16, ContainerError> {
    let b = data.get(pos..pos + 2).ok_or(ContainerError::Invalid)?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let len = (payload.len() + 2) as u16;
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn drops_exif_and_iptc_but_preserves_icc_and_scan() {
        let mut input = vec![0xFF, 0xD8];
        input.extend(segment(0xE0, b"JFIF\0"));
        input.extend(segment(0xE1, b"Exif\0\0secret"));
        input.extend(segment(0xE2, b"ICC_PROFILE\0profile"));
        input.extend(segment(0xED, b"Photoshop 3.0\0IPTC"));
        input.extend(segment(0xDA, b"scan"));
        input.extend_from_slice(b"IMAGE-DATA\xFF\xD9");
        let (out, removed) = strip(&input, false).unwrap();
        assert_eq!(removed, 2);
        assert!(out.windows(4).any(|w| w == b"JFIF"));
        assert!(out.windows(3).any(|w| w == b"ICC"));
        assert!(!out.windows(4).any(|w| w == b"Exif"));
        assert!(!out.windows(4).any(|w| w == b"IPTC"));
        assert!(out.ends_with(b"IMAGE-DATA\xFF\xD9"));
    }

    #[test]
    fn c2pa_app11_requires_explicit_choice() {
        let mut input = vec![0xFF, 0xD8];
        input.extend(segment(0xEB, b"JUMBF manifest"));
        input.extend(segment(0xDA, b"scan"));
        input.extend_from_slice(b"pixels\xFF\xD9");
        assert_eq!(strip(&input, false).unwrap().1, 0);
        let (cleaned, provenance) = strip(&input, true).unwrap();
        assert_eq!(provenance, 1);
        assert!(!cleaned.windows(5).any(|w| w == b"JUMBF"));
    }
}
