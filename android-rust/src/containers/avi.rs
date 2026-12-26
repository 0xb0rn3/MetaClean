//! Conservative RIFF/AVI metadata removal.
use super::ContainerError;

const RIFF: &[u8; 4] = b"RIFF";
const LIST: &[u8; 4] = b"LIST";
const INFO: &[u8; 4] = b"INFO";

/// Detect AVI or AVIX using the RIFF signature.
pub fn sniff(input: &[u8]) -> bool {
    input.len() >= 12 && &input[..4] == RIFF
        && (&input[8..12] == b"AVI " || &input[8..12] == b"AVIX")
}

fn write_chunk(output: &mut Vec<u8>, id: &[u8], payload: &[u8]) -> Result<(), ContainerError> {
    let size = u32::try_from(payload.len()).map_err(|_| ContainerError::Unsupported)?;
    output.extend_from_slice(id);
    output.extend_from_slice(&size.to_le_bytes());
    output.extend_from_slice(payload);
    if payload.len() & 1 == 1 { output.push(0); }
    Ok(())
}

fn rewrite_chunks(input: &[u8], depth: usize) -> Result<(Vec<u8>, usize), ContainerError> {
    if depth > 16 { return Err(ContainerError::Unsupported); }
    let mut output = Vec::with_capacity(input.len());
    let mut position = 0usize;
    let mut removed = 0usize;
    while position < input.len() {
        if input.len() - position < 8 { return Err(ContainerError::Unsupported); }
        let id = &input[position..position + 4];
        let size = u32::from_le_bytes(input[position + 4..position + 8].try_into().map_err(|_| ContainerError::Unsupported)?) as usize;
        let payload_start = position.checked_add(8).ok_or(ContainerError::Unsupported)?;
        let payload_end = payload_start.checked_add(size).filter(|end| *end <= input.len()).ok_or(ContainerError::Unsupported)?;
        let padded_end = payload_end.checked_add(size & 1).filter(|end| *end <= input.len()).ok_or(ContainerError::Unsupported)?;
        let payload = &input[payload_start..payload_end];
        if id == LIST {
            if payload.len() < 4 { return Err(ContainerError::Unsupported); }
            let list_type = &payload[..4];
            if list_type == INFO {
                removed += 1;
            } else {
                let (children, count) = rewrite_chunks(&payload[4..], depth + 1)?;
                removed += count;
                let mut new_payload = Vec::with_capacity(4 + children.len());
                new_payload.extend_from_slice(list_type);
                new_payload.extend_from_slice(&children);
                write_chunk(&mut output, id, &new_payload)?;
            }
        } else {
            output.extend_from_slice(&input[position..padded_end]);
        }
        if padded_end <= position { return Err(ContainerError::Unsupported); }
        position = padded_end;
    }
    Ok((output, removed))
}

/// Remove LIST INFO chunks while preserving AVI stream payloads.
pub fn strip(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    if !sniff(input) { return Err(ContainerError::Unsupported); }
    let mut output = Vec::with_capacity(input.len());
    let mut position = 0usize;
    let mut removed = 0usize;
    let mut saw_avi = false;
    while position < input.len() {
        if input.len() - position < 12 || &input[position..position + 4] != RIFF {
            return Err(ContainerError::Unsupported);
        }
        let riff_size = u32::from_le_bytes(input[position + 4..position + 8].try_into().map_err(|_| ContainerError::Unsupported)?) as usize;
        if riff_size < 4 { return Err(ContainerError::Unsupported); }
        let payload_start = position + 8;
        let riff_end = payload_start.checked_add(riff_size).filter(|end| *end <= input.len()).ok_or(ContainerError::Unsupported)?;
        let riff_type = &input[payload_start..payload_start + 4];
        if riff_type != b"AVI " && riff_type != b"AVIX" { return Err(ContainerError::Unsupported); }
        if riff_type == b"AVI " { saw_avi = true; }
        let (chunks, count) = rewrite_chunks(&input[payload_start + 4..riff_end], 0)?;
        removed += count;
        let new_size = u32::try_from(4usize.checked_add(chunks.len()).ok_or(ContainerError::Unsupported)?)
            .map_err(|_| ContainerError::Unsupported)?;
        output.extend_from_slice(RIFF);
        output.extend_from_slice(&new_size.to_le_bytes());
        output.extend_from_slice(riff_type);
        output.extend_from_slice(&chunks);
        position = riff_end;
    }
    if !saw_avi { return Err(ContainerError::Unsupported); }
    Ok((output, removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        output.extend_from_slice(id);
        output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        output.extend_from_slice(payload);
        if payload.len() & 1 == 1 { output.push(0); }
        output
    }

    fn fixture() -> Vec<u8> {
        let info_data = chunk(b"INAM", b"private title");
        let mut info_payload = b"INFO".to_vec();
        info_payload.extend(info_data);
        let list = chunk(b"LIST", &info_payload);
        let movi_chunk = chunk(b"00dc", b"video");
        let mut movi_payload = b"movi".to_vec();
        movi_payload.extend(movi_chunk);
        let movi = chunk(b"LIST", &movi_payload);
        let mut body = b"AVI ".to_vec();
        body.extend(list);
        body.extend(movi);
        let mut file = b"RIFF".to_vec();
        file.extend_from_slice(&(body.len() as u32).to_le_bytes());
        file.extend(body);
        file
    }

    #[test]
    fn strips_info_and_preserves_movi_payload() {
        let input = fixture();
        let (output, removed) = strip(&input).unwrap();
        assert_eq!(removed, 1);
        assert!(output.windows(5).any(|part| part == b"video"));
        assert!(!output.windows(13).any(|part| part == b"private title"));
        assert_eq!(u32::from_le_bytes(output[4..8].try_into().unwrap()) as usize, output.len() - 8);
        assert_eq!(strip(&output).unwrap().1, 0);
    }

    #[test]
    fn malformed_riff_is_unsupported() {
        assert_eq!(strip(b"RIFF\xFF\xFF\xFF\xFFAVI ").unwrap_err(), ContainerError::Unsupported);
    }
}
