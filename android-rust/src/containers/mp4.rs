use super::ContainerError;

const C2PA_UUID: [u8; 16] = [
    0xD8, 0xFE, 0xC3, 0xD6, 0x1B, 0x0E, 0x48, 0x3C,
    0x92, 0x97, 0x58, 0x28, 0x87, 0x7E, 0xC4, 0x81,
];

/// Restrict metadata writes to common video/movie BMFF brands. HEIF/HEIC,
/// AVIF and unknown brands remain inspect-only until item/property reference
/// handling has separate fixture coverage.
pub fn is_supported_video(input: &[u8]) -> bool {
    if input.len() < 16 || &input[4..8] != b"ftyp" {
        return false;
    }
    let major = &input[8..12];
    let excluded = [
        b"heic", b"heix", b"hevc", b"hevx", b"mif1", b"msf1", b"avif", b"avis",
    ];
    if excluded.iter().any(|brand| brand.as_slice() == major) {
        return false;
    }
    let compatible = input.get(16..).unwrap_or_default();
    let supported = [
        b"isom", b"iso2", b"iso5", b"iso6", b"mp41", b"mp42", b"avc1",
        b"qt  ", b"M4V ", b"3gp4", b"3gp5", b"3gp6", b"3g2a", b"dash",
        b"MSNV", b"M4A ", b"M4B ",
    ];
    supported.iter().any(|brand| brand.as_slice() == major)
        || compatible.as_chunks::<4>().0.iter().any(|candidate| {
            supported.iter().any(|brand| brand.as_slice() == candidate)
        })
}

pub fn strip(input: &[u8], remove_content_credentials: bool) -> Result<(Vec<u8>, usize), ContainerError> {
    if !is_supported_video(input) { return Err(ContainerError::Unsupported); }
    let (out, count) = rewrite_boxes(input, remove_content_credentials, 0)?;
    if out.len() < 8 { return Err(ContainerError::Invalid); }
    Ok((out, count))
}

fn rewrite_boxes(data: &[u8], remove_c2pa: bool, depth: usize) -> Result<(Vec<u8>, usize), ContainerError> {
    if depth > 16 { return Err(ContainerError::LimitExceeded); }
    let mut output = Vec::with_capacity(data.len());
    let mut pos = 0usize;
    let mut removed = 0usize;

    while pos < data.len() {
        if data.len() - pos < 8 { return Err(ContainerError::Invalid); }
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().map_err(|_| ContainerError::Invalid)?);
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().map_err(|_| ContainerError::Invalid)?;
        let (header_len, box_size, large_size) = if size32 == 1 {
            if data.len() - pos < 16 { return Err(ContainerError::Invalid); }
            let size64 = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().map_err(|_| ContainerError::Invalid)?);
            (16usize, usize::try_from(size64).map_err(|_| ContainerError::LimitExceeded)?, true)
        } else if size32 == 0 {
            (8usize, data.len() - pos, false)
        } else {
            (8usize, size32 as usize, false)
        };
        if box_size < header_len { return Err(ContainerError::Invalid); }
        let end = pos.checked_add(box_size).ok_or(ContainerError::LimitExceeded)?;
        if end > data.len() { return Err(ContainerError::Invalid); }
        let payload = &data[pos + header_len..end];

        let c2pa_box = kind == *b"uuid" && payload.len() >= 16 && payload[..16] == C2PA_UUID;
        if kind == *b"udta" || (remove_c2pa && c2pa_box) {
            append_free_box(&mut output, box_size, large_size)?;
            removed += 1;
            pos = end;
            continue;
        }

        let is_container = matches!(&kind, b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" |
            b"dinf" | b"edts" | b"mvex" | b"moof" | b"traf" | b"mfra" | b"iprp" | b"ipco" | b"meta");
        let new_payload = if is_container {
            let prefix_len = if kind == *b"meta" { 4 } else { 0 };
            if payload.len() < prefix_len { return Err(ContainerError::Invalid); }
            let prefix = &payload[..prefix_len];
            let (rewritten, child_removed) = rewrite_children(&payload[prefix_len..], remove_c2pa, depth + 1, kind == *b"meta")?;
            removed += child_removed;
            let mut new_payload = Vec::with_capacity(payload.len());
            new_payload.extend_from_slice(prefix);
            new_payload.extend_from_slice(&rewritten);
            new_payload
        } else {
            payload.to_vec()
        };
        append_box(&mut output, &kind, &new_payload, large_size)?;
        pos = end;
    }
    Ok((output, removed))
}

fn rewrite_children(data: &[u8], remove_c2pa: bool, depth: usize, in_meta: bool) -> Result<(Vec<u8>, usize), ContainerError> {
    if !in_meta { return rewrite_boxes(data, remove_c2pa, depth); }
    let mut output = Vec::with_capacity(data.len());
    let mut pos = 0usize;
    let mut removed = 0usize;
    while pos < data.len() {
        if data.len() - pos < 8 { return Err(ContainerError::Invalid); }
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().map_err(|_| ContainerError::Invalid)?);
        let kind = &data[pos + 4..pos + 8];
        let large_size = size32 == 1;
        let size = if large_size {
            if data.len() - pos < 16 { return Err(ContainerError::Invalid); }
            usize::try_from(u64::from_be_bytes(data[pos + 8..pos + 16].try_into().map_err(|_| ContainerError::Invalid)?))
                .map_err(|_| ContainerError::LimitExceeded)?
        } else if size32 == 0 {
            data.len() - pos
        } else {
            size32 as usize
        };
        if size < 8 || pos.checked_add(size).filter(|end| *end <= data.len()).is_none() {
            return Err(ContainerError::Invalid);
        }
        if kind == b"ilst" || kind == b"keys" || kind == b"xml " || kind == b"bxml" {
            append_free_box(&mut output, size, large_size)?;
            removed += 1;
        } else {
            let (rewritten, nested_removed) = rewrite_boxes(&data[pos..pos + size], remove_c2pa, depth + 1)?;
            output.extend(rewritten);
            removed += nested_removed;
        }
        pos += size;
    }
    Ok((output, removed))
}

fn append_free_box(output: &mut Vec<u8>, box_size: usize, large: bool) -> Result<(), ContainerError> {
    // Keep the original atom size and all following media offsets unchanged.
    // A same-size free atom carries none of the removed metadata payload.
    let header_len = if large { 16usize } else { 8usize };
    if box_size < header_len {
        return Err(ContainerError::Invalid);
    }
    if large {
        let size = u64::try_from(box_size).map_err(|_| ContainerError::LimitExceeded)?;
        output.extend_from_slice(&1u32.to_be_bytes());
        output.extend_from_slice(b"free");
        output.extend_from_slice(&size.to_be_bytes());
    } else {
        let size = u32::try_from(box_size).map_err(|_| ContainerError::LimitExceeded)?;
        output.extend_from_slice(&size.to_be_bytes());
        output.extend_from_slice(b"free");
    }
    let payload_len = box_size.checked_sub(header_len).ok_or(ContainerError::Invalid)?;
    let end = output.len().checked_add(payload_len).ok_or(ContainerError::LimitExceeded)?;
    output.resize(end, 0);
    Ok(())
}

fn append_box(output: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8], large: bool) -> Result<(), ContainerError> {
    if large {
        let size = u64::try_from(payload.len() + 16).map_err(|_| ContainerError::LimitExceeded)?;
        output.extend_from_slice(&1u32.to_be_bytes());
        output.extend_from_slice(kind);
        output.extend_from_slice(&size.to_be_bytes());
    } else {
        let size = u32::try_from(payload.len() + 8).map_err(|_| ContainerError::LimitExceeded)?;
        output.extend_from_slice(&size.to_be_bytes());
        output.extend_from_slice(kind);
    }
    output.extend_from_slice(payload);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn drops_udta_and_preserves_media_data() {
        let ftyp = box_bytes(b"ftyp", b"isom\0\0\0\0isom");
        let mdat = box_bytes(b"mdat", b"video-samples");
        let udta = box_bytes(b"udta", b"private location and title");
        let moov = box_bytes(b"moov", &udta);
        let mut input = ftyp;
        input.extend(mdat);
        input.extend(moov);
        let (out, removed) = strip(&input, false).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(out.len(), input.len(), "metadata replacement must preserve atom offsets");
        assert!(!out.windows(8).any(|w| w == b"private "));
        assert!(out.windows(13).any(|w| w == b"video-samples"));
    }

    #[test]
    fn drops_c2pa_uuid_only_after_opt_in() {
        let ftyp = box_bytes(b"ftyp", b"isom\0\0\0\0isom");
        let mut c2pa_payload = C2PA_UUID.to_vec();
        c2pa_payload.extend_from_slice(b"manifest");
        let uuid = box_bytes(b"uuid", &c2pa_payload);
        let mut input = ftyp;
        input.extend(uuid);
        assert_eq!(strip(&input, false).unwrap().1, 0);
        let (out, removed) = strip(&input, true).unwrap();
        assert_eq!(removed, 1);
        assert!(!out.windows(8).any(|w| w == b"manifest"));
    }
    #[test]
    fn m4a_brand_is_accepted_as_iso_bmff_audio() {
        let m4a = box_bytes(b"ftyp", b"M4A \0\0\0\0M4A isom");
        assert!(is_supported_video(&m4a));
    }

    #[test]
    fn heif_and_avif_brands_are_not_written_by_the_video_cleaner() {
        let heic = box_bytes(b"ftyp", b"heic\0\0\0\0mif1heic");
        let avif = box_bytes(b"ftyp", b"avif\0\0\0\0mif1avif");
        assert!(!is_supported_video(&heic));
        assert!(!is_supported_video(&avif));
        assert_eq!(strip(&heic, false).unwrap_err(), ContainerError::Unsupported);
        assert_eq!(strip(&avif, false).unwrap_err(), ContainerError::Unsupported);
    }

}
