//! Conservative EBML metadata removal for Matroska and WebM.
use super::ContainerError;

const EBML: u64 = 0x1A45_DFA3;
const SEGMENT: u64 = 0x1853_8067;
const INFO: u64 = 0x1549_A966;
const TAGS: u64 = 0x1254_C367;
const DATE_UTC: u64 = 0x4461;

#[derive(Debug, Clone, Copy)]
struct Vint { value: u64, length: usize, unknown: bool }

fn read_vint(data: &[u8], offset: usize, is_id: bool) -> Result<Vint, ContainerError> {
    let first = *data.get(offset).ok_or(ContainerError::Unsupported)?;
    if first == 0 { return Err(ContainerError::Unsupported); }
    let length = first.leading_zeros() as usize + 1;
    if length > if is_id { 4 } else { 8 }
        || offset.checked_add(length).is_none_or(|end| end > data.len()) {
        return Err(ContainerError::Unsupported);
    }

    let mut value = 0u64;
    for index in 0..length {
        let mut byte = data[offset + index];
        if index == 0 && !is_id { byte &= (1u8 << (8 - length)) - 1; }
        value = (value << 8) | u64::from(byte);
    }
    if is_id {
        value = 0;
        for index in 0..length { value = (value << 8) | u64::from(data[offset + index]); }
        Ok(Vint { value, length, unknown: false })
    } else {
        let unknown = value == ((1u64 << (7 * length)) - 1);
        Ok(Vint { value, length, unknown })
    }
}

fn encode_size(size: usize) -> Result<Vec<u8>, ContainerError> {
    let size = u64::try_from(size).map_err(|_| ContainerError::Unsupported)?;
    for length in 1..=8usize {
        let bits = 7 * length;
        if size < (1u64 << bits) - 1 {
            let encoded = size | (1u64 << bits);
            let bytes = encoded.to_be_bytes();
            return Ok(bytes[8 - length..].to_vec());
        }
    }
    Err(ContainerError::Unsupported)
}

#[derive(Debug, Clone, Copy)]
struct Element<'a> {
    id: u64,
    id_len: usize,
    size_len: usize,
    payload: &'a [u8],
    end: usize,
    unknown_size: bool,
}

fn parse_element(data: &[u8], offset: usize, allow_unknown: bool) -> Result<Element<'_>, ContainerError> {
    let id = read_vint(data, offset, true)?;
    let size_offset = offset.checked_add(id.length).ok_or(ContainerError::Unsupported)?;
    let size = read_vint(data, size_offset, false)?;
    if size.unknown && !allow_unknown { return Err(ContainerError::Unsupported); }
    let payload_offset = size_offset.checked_add(size.length).ok_or(ContainerError::Unsupported)?;
    let payload_end = if size.unknown {
        data.len()
    } else {
        payload_offset.checked_add(usize::try_from(size.value).map_err(|_| ContainerError::Unsupported)?)
            .filter(|end| *end <= data.len()).ok_or(ContainerError::Unsupported)?
    };
    Ok(Element {
        id: id.value, id_len: id.length, size_len: size.length,
        payload: &data[payload_offset..payload_end], end: payload_end,
        unknown_size: size.unknown,
    })
}

fn wrap_element(original: &[u8], offset: usize, element: Element<'_>, payload: &[u8]) -> Result<Vec<u8>, ContainerError> {
    let id_end = offset.checked_add(element.id_len).ok_or(ContainerError::Unsupported)?;
    let id_bytes = original.get(offset..id_end).ok_or(ContainerError::Unsupported)?;
    let size_bytes = if element.unknown_size {
        let size_end = id_end.checked_add(element.size_len).ok_or(ContainerError::Unsupported)?;
        original.get(id_end..size_end).ok_or(ContainerError::Unsupported)?.to_vec()
    } else {
        encode_size(payload.len())?
    };
    let mut output = Vec::with_capacity(id_bytes.len() + size_bytes.len() + payload.len());
    output.extend_from_slice(id_bytes);
    output.extend_from_slice(&size_bytes);
    output.extend_from_slice(payload);
    Ok(output)
}

fn rewrite_info(payload: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    let mut output = Vec::with_capacity(payload.len());
    let mut position = 0usize;
    let mut removed = 0usize;
    while position < payload.len() {
        let element = parse_element(payload, position, false)?;
        if element.id == DATE_UTC {
            removed += 1;
        } else {
            output.extend_from_slice(&payload[position..element.end]);
        }
        if element.end <= position { return Err(ContainerError::Unsupported); }
        position = element.end;
    }
    Ok((output, removed))
}

fn rewrite_segment(payload: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    let mut output = Vec::with_capacity(payload.len());
    let mut position = 0usize;
    let mut removed = 0usize;
    while position < payload.len() {
        let element = parse_element(payload, position, false)?;
        match element.id {
            TAGS => removed += 1,
            INFO => {
                let (new_info, count) = rewrite_info(element.payload)?;
                removed += count;
                if count > 0 {
                    output.extend_from_slice(&wrap_element(payload, position, element, &new_info)?);
                } else {
                    output.extend_from_slice(&payload[position..element.end]);
                }
            }
            _ => output.extend_from_slice(&payload[position..element.end]),
        }
        if element.end <= position { return Err(ContainerError::Unsupported); }
        position = element.end;
    }
    Ok((output, removed))
}

fn find_doc_type(input: &[u8]) -> Option<&[u8]> {
    let header = parse_element(input, 0, false).ok()?;
    if header.id != EBML { return None; }
    let mut position = 0usize;
    while position < header.payload.len() {
        let element = parse_element(header.payload, position, false).ok()?;
        if element.id == 0x4282 { return Some(element.payload); }
        position = element.end;
    }
    None
}

/// Detect Matroska and WebM by EBML signature and document type.
pub fn sniff(input: &[u8]) -> bool {
    input.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) && find_doc_type(input).is_some_and(|v| v == b"webm" || v == b"matroska")
}

/// True when the EBML document type is WebM.
pub fn is_webm(input: &[u8]) -> bool { find_doc_type(input).is_some_and(|v| v == b"webm") }

/// Strip Tags elements and DateUTC from Info. Cluster payloads are preserved.
///
/// Unsupported or malformed EBML is rejected; no re-encoding occurs.
pub fn strip(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    if !sniff(input) { return Err(ContainerError::Unsupported); }
    let mut output = Vec::with_capacity(input.len());
    let mut position = 0usize;
    let mut removed = 0usize;
    let mut saw_segment = false;
    while position < input.len() {
        let element = parse_element(input, position, true)?;
        match element.id {
            EBML => output.extend_from_slice(&input[position..element.end]),
            SEGMENT if !saw_segment => {
                saw_segment = true;
                let (children, count) = rewrite_segment(element.payload)?;
                removed += count;
                output.extend_from_slice(&wrap_element(input, position, element, &children)?);
            }
            _ => return Err(ContainerError::Unsupported),
        }
        if element.end <= position { return Err(ContainerError::Unsupported); }
        position = element.end;
    }
    if !saw_segment { return Err(ContainerError::Unsupported); }
    Ok((output, removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(id: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut output = id.to_vec();
        output.extend(encode_size(payload.len()).unwrap());
        output.extend_from_slice(payload);
        output
    }

    fn fixture(webm: bool) -> Vec<u8> {
        let doc_type = element(&[0x42, 0x82], if webm { b"webm" } else { b"matroska" });
        let header = element(&[0x1A, 0x45, 0xDF, 0xA3], &doc_type);
        let date = element(&[0x44, 0x61], b"date-value");
        let scale = element(&[0x2A, 0xD7, 0xB1], &[0x0F, 0x42, 0x40]);
        let mut info_payload = scale;
        info_payload.extend(date);
        let info = element(&[0x15, 0x49, 0xA9, 0x66], &info_payload);
        let tags = element(&[0x12, 0x54, 0xC3, 0x67], b"private-tags");
        let cluster = element(&[0x1F, 0x43, 0xB6, 0x75], b"cluster-data");
        let mut segment_payload = info;
        segment_payload.extend(tags);
        segment_payload.extend(cluster);
        let segment = element(&[0x18, 0x53, 0x80, 0x67], &segment_payload);
        [header, segment].concat()
    }

    #[test]
    fn strips_tags_and_date_but_preserves_cluster_payload() {
        let input = fixture(false);
        let (output, removed) = strip(&input).unwrap();
        assert_eq!(removed, 2);
        assert!(output.windows(12).any(|part| part == b"cluster-data"));
        assert!(!output.windows(12).any(|part| part == b"private-tags"));
        assert!(!output.windows(10).any(|part| part == b"date-value"));
        assert_eq!(strip(&output).unwrap().1, 0);
    }

    #[test]
    fn sniffs_webm_from_document_type() {
        assert!(sniff(&fixture(true)));
        assert!(is_webm(&fixture(true)));
        assert!(!is_webm(&fixture(false)));
    }

    #[test]
    fn malformed_ebml_is_unsupported() {
        assert_eq!(strip(b"\x1A\x45\xDF\xA3\xFF").unwrap_err(), ContainerError::Unsupported);
    }
}
