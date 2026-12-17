use super::ContainerError;

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1A\n";
const C2PA_CHUNK: &[u8; 4] = b"caBX";

pub fn strip(input: &[u8], remove_content_credentials: bool) -> Result<(Vec<u8>, usize), ContainerError> {
    if input.len() < 20 || !input.starts_with(SIGNATURE) { return Err(ContainerError::Invalid); }
    let mut output = Vec::with_capacity(input.len());
    output.extend_from_slice(SIGNATURE);
    let mut pos = 8usize;
    let mut removed = 0usize;
    let mut saw_iend = false;

    while pos < input.len() {
        if input.len() - pos < 12 { return Err(ContainerError::Invalid); }
        let length = u32::from_be_bytes(input[pos..pos + 4].try_into().map_err(|_| ContainerError::Invalid)?) as usize;
        if length > 512 * 1024 * 1024 { return Err(ContainerError::LimitExceeded); }
        let end = pos.checked_add(12).and_then(|v| v.checked_add(length)).ok_or(ContainerError::LimitExceeded)?;
        if end > input.len() { return Err(ContainerError::Invalid); }
        let kind = &input[pos + 4..pos + 8];
        let payload_end = pos + 8 + length;
        let expected_crc = u32::from_be_bytes(input[payload_end..end].try_into().map_err(|_| ContainerError::Invalid)?);
        if crc32(&input[pos + 4..payload_end]) != expected_crc { return Err(ContainerError::Invalid); }

        let text_chunk = kind == b"tEXt" || kind == b"zTXt" || kind == b"iTXt";
        let standard_metadata = text_chunk || kind == b"eXIf" || kind == b"tIME";
        let remove = standard_metadata || (remove_content_credentials && kind == C2PA_CHUNK);
        if remove { removed += 1; } else { output.extend_from_slice(&input[pos..end]); }
        if kind == b"IEND" {
            saw_iend = true;
            if end != input.len() { return Err(ContainerError::Invalid); }
            break;
        }
        pos = end;
    }
    if !saw_iend { return Err(ContainerError::Invalid); }
    Ok((output, removed))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(kind);
        body.extend_from_slice(data);
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
        out
    }

    #[test]
    fn strips_text_exif_and_time_but_preserves_pixels_and_icc() {
        let mut input = SIGNATURE.to_vec();
        input.extend(chunk(b"IHDR", &[0; 13]));
        input.extend(chunk(b"iCCP", b"colour-profile"));
        input.extend(chunk(b"tEXt", b"parameters\0steps: 30"));
        input.extend(chunk(b"eXIf", b"camera-data"));
        input.extend(chunk(b"IDAT", b"compressed-pixels"));
        input.extend(chunk(b"IEND", b""));
        let (out, removed) = strip(&input, false).unwrap();
        assert_eq!(removed, 2);
        assert!(out.windows(14).any(|w| w == b"colour-profile"));
        assert!(out.windows(17).any(|w| w == b"compressed-pixels"));
        assert!(!out.windows(10).any(|w| w == b"parameters"));
    }

    #[test]
    fn c2pa_cabx_requires_explicit_choice() {
        let mut input = SIGNATURE.to_vec();
        input.extend(chunk(b"IHDR", &[0; 13]));
        input.extend(chunk(b"caBX", b"JUMBF-C2PA"));
        input.extend(chunk(b"IDAT", b"pixels"));
        input.extend(chunk(b"IEND", b""));
        assert_eq!(strip(&input, false).unwrap().1, 0);
        assert_eq!(strip(&input, true).unwrap().1, 1);
    }

    #[test]
    fn rejects_corrupt_chunk_crc() {
        let mut input = SIGNATURE.to_vec();
        input.extend(chunk(b"IHDR", &[0; 13]));
        input.extend(chunk(b"IDAT", b"pixels"));
        input.extend(chunk(b"IEND", b""));
        let last_crc = input.len() - 1;
        input[last_crc] ^= 0xFF;
        assert_eq!(strip(&input, false).unwrap_err(), ContainerError::Invalid);
    }
}
