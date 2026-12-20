use super::ContainerError;

/// GIF cleaner. Keeps everything needed to render and loop the image
/// (graphic control, plain text, NETSCAPE/ANIMEXTS loop blocks, image data).
/// Removes comment extensions and every other application extension, which
/// is where XMP packets and editor identifiers live.
pub fn strip(input: &[u8]) -> Result<(Vec<u8>, usize), ContainerError> {
    if input.len() < 14 || !(input.starts_with(b"GIF87a") || input.starts_with(b"GIF89a")) {
        return Err(ContainerError::Invalid);
    }
    let packed = input[10];
    let mut pos = 13usize;
    if packed & 0x80 != 0 {
        pos = pos.checked_add(3usize << ((packed & 0x07) + 1)).ok_or(ContainerError::Invalid)?;
    }
    if pos > input.len() { return Err(ContainerError::Invalid); }

    let mut output = Vec::with_capacity(input.len());
    output.extend_from_slice(&input[..pos]);
    let mut removed = 0usize;

    loop {
        let marker = *input.get(pos).ok_or(ContainerError::Invalid)?;
        match marker {
            0x3B => {
                output.push(0x3B);
                if pos + 1 != input.len() { return Err(ContainerError::Invalid); }
                return Ok((output, removed));
            }
            0x21 => {
                let label = *input.get(pos + 1).ok_or(ContainerError::Invalid)?;
                let end = if label == 0xFF {
                    // Application extension: fixed 11 byte header block, then sub-blocks.
                    if input.get(pos + 2) != Some(&11) { return Err(ContainerError::Invalid); }
                    let id = input.get(pos + 3..pos + 14).ok_or(ContainerError::Invalid)?;
                    let end = skip_sub_blocks(input, pos + 14)?;
                    let keep = id == b"NETSCAPE2.0" || id == b"ANIMEXTS1.0";
                    if !keep { removed += 1; pos = end; continue; }
                    end
                } else {
                    let end = skip_sub_blocks(input, pos + 2)?;
                    if label == 0xFE { removed += 1; pos = end; continue; }
                    end
                };
                output.extend_from_slice(&input[pos..end]);
                pos = end;
            }
            0x2C => {
                let desc = input.get(pos..pos + 10).ok_or(ContainerError::Invalid)?;
                let mut p = pos + 10;
                if desc[9] & 0x80 != 0 {
                    p = p.checked_add(3usize << ((desc[9] & 0x07) + 1)).ok_or(ContainerError::Invalid)?;
                }
                p = p.checked_add(1).ok_or(ContainerError::Invalid)?; // LZW minimum code size
                let end = skip_sub_blocks(input, p)?;
                output.extend_from_slice(&input[pos..end]);
                pos = end;
            }
            _ => return Err(ContainerError::Invalid),
        }
    }
}

fn skip_sub_blocks(input: &[u8], mut pos: usize) -> Result<usize, ContainerError> {
    loop {
        let len = *input.get(pos).ok_or(ContainerError::Invalid)? as usize;
        pos += 1;
        if len == 0 { return Ok(pos); }
        pos = pos.checked_add(len).ok_or(ContainerError::Invalid)?;
        if pos > input.len() { return Err(ContainerError::Invalid); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Vec<u8> {
        let mut v = b"GIF89a".to_vec();
        v.extend_from_slice(&[1, 0, 1, 0, 0x80, 0, 0]); // 1x1, 2 colour global table
        v.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        v
    }
    fn frame() -> Vec<u8> {
        vec![0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0]
    }
    fn comment(text: &[u8]) -> Vec<u8> {
        let mut v = vec![0x21, 0xFE, text.len() as u8];
        v.extend_from_slice(text);
        v.push(0);
        v
    }
    fn app(id: &[u8; 11], data: &[u8]) -> Vec<u8> {
        let mut v = vec![0x21, 0xFF, 11];
        v.extend_from_slice(id);
        v.push(data.len() as u8);
        v.extend_from_slice(data);
        v.push(0);
        v
    }

    #[test]
    fn removes_comment_and_xmp_but_keeps_loop_and_image() {
        let mut g = base();
        g.extend(comment(b"made with Editor 9"));
        g.extend(app(b"XMP DataXMP", b"<x:xmpmeta/>"));
        g.extend(app(b"NETSCAPE2.0", &[1, 0, 0]));
        g.extend(frame());
        g.push(0x3B);
        let (out, removed) = strip(&g).unwrap();
        assert_eq!(removed, 2);
        assert!(!out.windows(6).any(|w| w == b"Editor"));
        assert!(out.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert!(out.ends_with(&[0x3B]));
        assert_eq!(strip(&out).unwrap().1, 0);
    }

    #[test]
    fn clean_file_reports_zero_removed() {
        let mut g = base();
        g.extend(frame());
        g.push(0x3B);
        let (out, removed) = strip(&g).unwrap();
        assert_eq!(removed, 0);
        assert_eq!(out, g);
    }

    #[test]
    fn truncated_input_is_invalid() {
        let mut g = base();
        g.extend(frame());
        assert_eq!(strip(&g).unwrap_err(), ContainerError::Invalid);
    }
}
