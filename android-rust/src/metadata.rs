use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use std::io::Read;

use crate::ai_metadata::{classify, AiEvidence, AiEvidenceKind};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataFinding {
    pub group: String,
    pub key: String,
    pub value: String,
    pub ai_evidence: Vec<AiEvidence>,
    pub content_credentials: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataReport {
    pub format: String,
    pub findings: Vec<MetadataFinding>,
    pub inspection_complete: bool,
}

impl MetadataReport {
    fn new(format: &str) -> Self {
        Self { format: format.into(), findings: Vec::new(), inspection_complete: true }
    }

    fn text(&mut self, group: &str, key: &str, value: &str) {
        let value = value.trim_matches(char::from(0)).trim();
        if value.is_empty() { return; }
        for platform in classify_social_platforms(key, value) {
            self.platform_marker(platform, key);
        }
        let ai_evidence = classify(key, value);
        self.findings.push(MetadataFinding {
            group: group.into(),
            key: key.into(),
            value: value.chars().take(8192).collect(),
            content_credentials: ai_evidence.iter().any(|e| e.kind == AiEvidenceKind::ContentCredentials),
            ai_evidence,
        });
    }

    fn platform_marker(&mut self, platform: &str, source: &str) {
        let key = format!("{platform} app marker");
        if self.findings.iter().any(|finding| {
            finding.group == "Social platform metadata" && finding.key == key
        }) {
            return;
        }
        self.findings.push(MetadataFinding {
            group: "Social platform metadata".into(),
            key,
            value: format!(
                "Recognized {platform} app metadata in {source}. This is an embedded app marker, not proof of upload history or account ownership."
            ),
            ai_evidence: Vec::new(),
            content_credentials: false,
        });
    }

    fn marker(&mut self, label: &str, group: &str) {
        self.findings.push(MetadataFinding {
            group: group.into(),
            key: label.into(),
            value: format!("{label} container marker detected"),
            ai_evidence: Vec::new(),
            content_credentials: group == "Content Credentials",
        });
    }

    fn c2pa(&mut self, location: &str) {
        self.findings.push(MetadataFinding {
            group: "Content Credentials".into(),
            key: "C2PA / JUMBF manifest".into(),
            value: format!("Embedded C2PA manifest store detected in {location}. Removing it is a separate opt-in and removes the embedded provenance record."),
            ai_evidence: classify("C2PA manifest", "JUMBF Content Credentials"),
            content_credentials: true,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectError {
    Unsupported,
    Invalid,
    LimitExceeded,
}


/// Inspect an Android media file without loading the full file into a heap
/// buffer. The mapping is read-only; callers must keep the file descriptor
/// alive until this function returns. This is intended for a single selected
/// item, not for mapping every file during a gallery scan.
pub fn inspect_file(file: &std::fs::File) -> Result<MetadataReport, FileInspectError> {
    let size = file.metadata().map_err(FileInspectError::Io)?.len();
    if size == 0 {
        return Err(FileInspectError::Invalid);
    }
    if size > isize::MAX as u64 {
        return Err(FileInspectError::LimitExceeded);
    }
    let mapped = unsafe {
        memmap2::MmapOptions::new()
            .map(file)
            .map_err(FileInspectError::Io)?
    };
    inspect(&mapped).map_err(FileInspectError::Inspect)
}

#[derive(Debug, thiserror::Error)]
pub enum FileInspectError {
    #[error("media file is empty or structurally invalid")]
    Invalid,
    #[error("media file is too large to map on this device")]
    LimitExceeded,
    #[error("could not map media file: {0}")]
    Io(#[source] std::io::Error),
    #[error("media inspection failed: {0:?}")]
    Inspect(InspectError),
}

pub fn inspect(input: &[u8]) -> Result<MetadataReport, InspectError> {
    if input.starts_with(&[0xFF, 0xD8]) { return inspect_jpeg(input); }
    if input.starts_with(b"\x89PNG\r\n\x1A\n") { return inspect_png(input); }
    if input.starts_with(b"RIFF") && input.get(8..12) == Some(&b"WEBP"[..]) { return inspect_webp(input); }
    if input.starts_with(b"%PDF-") { return inspect_pdf(input); }
    if input.starts_with(b"PK\x03\x04") { return inspect_ooxml(input); }
    if input.starts_with(b"ID3") || input.starts_with(b"fLaC") ||
        (input.len() >= 2 && input[0] == 0xFF && input[1] & 0xE0 == 0xE0) ||
        (input.len() >= 12 && &input[..4] == b"RIFF" && &input[8..12] == b"WAVE") ||
        input.starts_with(b"OggS")
    { return inspect_audio(input); }
    if is_tiff(input) {
        let mut report = MetadataReport::new("TIFF / RAW image");
        inspect_tiff(input, &mut report);
        return Ok(report);
    }
    if is_bmff(input) { return inspect_bmff(input); }
    Err(InspectError::Unsupported)
}

fn is_tiff(input: &[u8]) -> bool {
    input.starts_with(b"II*\0") || input.starts_with(b"MM\0*")
}

fn inspect_ooxml(input: &[u8]) -> Result<MetadataReport, InspectError> {
    let mut report = MetadataReport::new("Office Open XML");
    let fields = crate::containers::ooxml::inspect_package(input).map_err(|error| match error {
        crate::containers::ContainerError::LimitExceeded => InspectError::LimitExceeded,
        crate::containers::ContainerError::Invalid => InspectError::Invalid,
        _ => InspectError::Unsupported,
    })?;
    for (key, value) in fields {
        report.text("OOXML document properties", &key, &value);
    }
    Ok(report)
}

fn inspect_pdf(input: &[u8]) -> Result<MetadataReport, InspectError> {
    let mut report = MetadataReport::new("PDF");
    for key in ["Title", "Author", "Subject", "Keywords", "Creator", "Producer", "CreationDate", "ModDate", "Trapped"] {
        if let Some(value) = pdf_info_value(input, key.as_bytes()) {
            report.text("PDF document information", key, &value);
        }
    }
    let has_xmp = find_ascii(input, b"x:xmpmeta") || find_ascii(input, b"xpacket") || find_ascii(input, b"adobe:ns:meta");
    if has_xmp {
        if let Some(start) = input.windows(9).position(|window| window == b"x:xmpmeta") {
            let start = input[..start].iter().rposition(|byte| *byte == b'<').unwrap_or(start);
            let tail = &input[start..];
            let end = tail.windows(12).position(|window| window == b"</x:xmpmeta>").map(|value| value + 12).unwrap_or(tail.len().min(8 * 1024 * 1024));
            inspect_text_blob("PDF XMP metadata", &tail[..end], &mut report);
        }
    }
    if find_ascii(input, b"jumbf") || find_ascii(input, b"c2pa") {
        report.c2pa("PDF embedded metadata");
    }
    // Compressed/object streams can hide fields that this lightweight reader
    // does not decode, so the UI must not label this inspection as complete.
    if find_ascii(input, b"/ObjStm") || find_ascii(input, b"/FlateDecode") || find_ascii(input, b"/Filter") {
        report.inspection_complete = false;
    }
    Ok(report)
}

fn pdf_info_value(input: &[u8], key: &[u8]) -> Option<String> {
    let mut token = Vec::with_capacity(key.len() + 1);
    token.push(b'/');
    token.extend_from_slice(key);
    let position = input.windows(token.len()).position(|window| window == token)?;
    let mut pos = position + token.len();
    while input.get(pos).is_some_and(|byte| byte.is_ascii_whitespace()) { pos += 1; }
    match *input.get(pos)? {
        b'(' => {
            pos += 1;
            let mut depth = 1usize;
            let mut value = Vec::new();
            while let Some(&byte) = input.get(pos) {
                pos += 1;
                match byte {
                    b'\\' => {
                        let escaped = *input.get(pos)?;
                        pos += 1;
                        value.push(match escaped {
                            b'n' => b'\n', b'r' => b'\r', b't' => b'\t',
                            b'b' => 8, b'f' => 12, other => other,
                        });
                    }
                    b'(' => { depth += 1; value.push(byte); }
                    b')' => {
                        depth -= 1;
                        if depth == 0 { break; }
                        value.push(byte);
                    }
                    _ => value.push(byte),
                }
            }
            if depth != 0 { return None; }
            Some(decode_pdf_string(&value))
        }
        b'<' => {
            pos += 1;
            let end = input[pos..].iter().position(|byte| *byte == b'>')? + pos;
            let hex: Vec<u8> = input[pos..end].iter().copied().filter(|byte| !byte.is_ascii_whitespace()).collect();
            let mut decoded = Vec::new();
            for pair in hex.chunks(2) {
                let high = (pair[0] as char).to_digit(16)? as u8;
                let low = if pair.len() > 1 { (pair[1] as char).to_digit(16)? as u8 } else { 0 };
                decoded.push((high << 4) | low);
            }
            Some(decode_pdf_string(&decoded))
        }
        _ => {
            let end = input[pos..].iter().position(|byte| byte.is_ascii_whitespace() || *byte == b'>').unwrap_or(input.len() - pos) + pos;
            Some(String::from_utf8_lossy(&input[pos..end]).into_owned())
        }
    }
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn decode_id3_text(bytes: &[u8]) -> String {
    let Some((&encoding, rest)) = bytes.split_first() else { return String::new(); };
    match encoding {
        1 | 2 => {
            let little = encoding == 1 && rest.starts_with(&[0xFF, 0xFE]);
            let data = if rest.starts_with(&[0xFF, 0xFE]) || rest.starts_with(&[0xFE, 0xFF]) { &rest[2..] } else { rest };
            let units: Vec<u16> = data.chunks_exact(2).map(|pair| {
                if little { u16::from_le_bytes([pair[0], pair[1]]) }
                else { u16::from_be_bytes([pair[0], pair[1]]) }
            }).collect();
            String::from_utf16_lossy(&units).trim_matches(char::from(0)).to_string()
        }
        _ => String::from_utf8_lossy(rest).trim_matches(char::from(0)).to_string(),
    }
}

fn parse_id3(input: &[u8], report: &mut MetadataReport) {
    if input.len() < 10 || !input.starts_with(b"ID3") { return; }
    let version = input[3];
    let size = ((input[6] as usize) << 21) | ((input[7] as usize) << 14) | ((input[8] as usize) << 7) | input[9] as usize;
    let end = 10usize.saturating_add(size).min(input.len());
    let mut pos = 10usize;
    while pos < end {
        let header = if version == 2 { 6 } else { 10 };
        if end - pos < header { break; }
        let id_len = if version == 2 { 3 } else { 4 };
        let id = String::from_utf8_lossy(&input[pos..pos + id_len]).into_owned();
        if id.bytes().all(|byte| byte == 0) { break; }
        let size = if version == 2 {
            ((input[pos + 3] as usize) << 16) | ((input[pos + 4] as usize) << 8) | input[pos + 5] as usize
        } else if version == 4 {
            ((input[pos + 4] as usize) << 21) | ((input[pos + 5] as usize) << 14) | ((input[pos + 6] as usize) << 7) | input[pos + 7] as usize
        } else {
            u32::from_be_bytes(input[pos + 4..pos + 8].try_into().unwrap_or([0;4])) as usize
        };
        pos += header;
        let frame_end = match pos.checked_add(size) { Some(value) if value <= end => value, _ => break };
        if (id.starts_with('T') && size > 1) || id == "COMM" || id == "COM" {
            report.text("ID3 audio metadata", &id, &decode_id3_text(&input[pos..frame_end]));
        }
        pos = frame_end;
    }
}

fn inspect_audio(input: &[u8]) -> Result<MetadataReport, InspectError> {
    let format = if input.starts_with(b"ID3") || (input.len() >= 2 && input[0] == 0xFF && input[1] & 0xE0 == 0xE0) { "MP3 / ID3" }
        else if input.starts_with(b"fLaC") { "FLAC" }
        else if input.starts_with(b"OggS") { "Ogg audio" }
        else { "WAV audio" };
    let mut report = MetadataReport::new(format);
    if input.starts_with(b"ID3") {
        parse_id3(input, &mut report);
    } else if input.starts_with(b"fLaC") {
        let mut pos = 4usize;
        let mut last = false;
        while !last {
            if input.len().saturating_sub(pos) < 4 { return Err(InspectError::Invalid); }
            let header = input[pos];
            last = header & 0x80 != 0;
            let kind = header & 0x7f;
            let size = ((input[pos + 1] as usize) << 16) | ((input[pos + 2] as usize) << 8) | input[pos + 3] as usize;
            pos += 4;
            let end = pos.checked_add(size).filter(|end| *end <= input.len()).ok_or(InspectError::Invalid)?;
            if kind == 4 {
                let block = &input[pos..end];
                if block.len() >= 8 {
                    let vendor_len = u32::from_le_bytes(block[..4].try_into().unwrap_or([0;4])) as usize;
                    let count_pos = 4usize.checked_add(vendor_len).filter(|value| *value + 4 <= block.len()).ok_or(InspectError::Invalid)?;
                    report.text("FLAC comments", "Vendor", &String::from_utf8_lossy(&block[4..count_pos]));
                    let count = u32::from_le_bytes(block[count_pos..count_pos + 4].try_into().unwrap_or([0;4])).min(20_000);
                    let mut cursor = count_pos + 4;
                    for _ in 0..count {
                        if cursor + 4 > block.len() { break; }
                        let length = u32::from_le_bytes(block[cursor..cursor + 4].try_into().unwrap_or([0;4])) as usize;
                        cursor += 4;
                        let Some(value) = block.get(cursor..cursor.saturating_add(length)) else { break; };
                        cursor += length;
                        let text = String::from_utf8_lossy(value);
                        if let Some((key, value)) = text.split_once('=') { report.text("FLAC comments", key, value); }
                    }
                }
            }
            pos = end;
        }
    } else if input.starts_with(b"OggS") {
        let marker = input.windows(8).position(|w| w == b"OpusTags").map(|p| p + 8)
            .or_else(|| input.windows(7).position(|w| w == b"\x03vorbis").map(|p| p + 7));
        if let Some(mut pos) = marker {
            if input.len().saturating_sub(pos) >= 4 {
                let vendor = u32::from_le_bytes(input[pos..pos + 4].try_into().unwrap_or([0;4])) as usize;
                pos += 4;
                if let Some(bytes) = input.get(pos..pos.saturating_add(vendor)) {
                    report.text("Ogg comments", "Vendor", &String::from_utf8_lossy(bytes));
                    pos += vendor;
                    if input.len().saturating_sub(pos) >= 4 {
                        let count = u32::from_le_bytes(input[pos..pos + 4].try_into().unwrap_or([0;4])).min(20_000);
                        pos += 4;
                        for _ in 0..count {
                            if input.len().saturating_sub(pos) < 4 { break; }
                            let length = u32::from_le_bytes(input[pos..pos + 4].try_into().unwrap_or([0;4])) as usize;
                            pos += 4;
                            let Some(value) = input.get(pos..pos.saturating_add(length)) else { break; };
                            pos += length;
                            let text = String::from_utf8_lossy(value);
                            if let Some((key, value)) = text.split_once('=') { report.text("Ogg comments", key, value); }
                        }
                    }
                }
            }
        }
    } else if input.len() >= 12 && &input[..4] == b"RIFF" {
        let mut pos = 12usize;
        while pos + 8 <= input.len() {
            let kind = &input[pos..pos + 4];
            let size = u32::from_le_bytes(input[pos + 4..pos + 8].try_into().unwrap_or([0;4])) as usize;
            let start = pos + 8;
            let end = match start.checked_add(size) { Some(value) if value <= input.len() => value, _ => return Err(InspectError::Invalid) };
            let data = &input[start..end];
            if kind == b"LIST" && data.starts_with(b"INFO") {
                let mut cursor = 4usize;
                while cursor + 8 <= data.len() {
                    let key = String::from_utf8_lossy(&data[cursor..cursor + 4]).into_owned();
                    let length = u32::from_le_bytes(data[cursor + 4..cursor + 8].try_into().unwrap_or([0;4])) as usize;
                    cursor += 8;
                    let value = data.get(cursor..cursor.saturating_add(length)).ok_or(InspectError::Invalid)?;
                    report.text("WAV INFO metadata", &key, &String::from_utf8_lossy(value));
                    cursor += length + (length & 1);
                }
            } else if matches!(kind, b"bext" | b"iXML" | b"axml" | b"cart") {
                inspect_text_blob("WAV broadcast metadata", data, &mut report);
            }
            pos = end + (size & 1);
        }
    }
    Ok(report)
}

fn inspect_jpeg(input: &[u8]) -> Result<MetadataReport, InspectError> {
    if input.len() < 4 || input[..2] != [0xFF, 0xD8] { return Err(InspectError::Invalid); }
    let mut report = MetadataReport::new("JPEG");
    let mut pos = 2usize;

    while pos < input.len() {
        if input[pos] != 0xFF { return Err(InspectError::Invalid); }
        while pos < input.len() && input[pos] == 0xFF { pos += 1; }
        let marker = *input.get(pos).ok_or(InspectError::Invalid)?;
        pos += 1;
        if marker == 0xD9 || marker == 0xDA { break; }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) { continue; }

        let len = read_be_u16(input, pos)? as usize;
        if len < 2 { return Err(InspectError::Invalid); }
        let end = pos.checked_add(len).ok_or(InspectError::LimitExceeded)?;
        if end > input.len() { return Err(InspectError::Invalid); }
        let payload = &input[pos + 2..end];

        match marker {
            0xE1 => {
                if payload.starts_with(b"Exif\0\0") {
                    report.marker("EXIF", "Camera metadata");
                    inspect_tiff(payload.get(6..).unwrap_or_default(), &mut report);
                } else if payload.starts_with(b"http://ns.adobe.com/xap/1.0/\0") {
                    report.marker("XMP", "Descriptive metadata");
                    let xmp = &payload[b"http://ns.adobe.com/xap/1.0/\0".len()..];
                    inspect_text_blob("XMP", xmp, &mut report);
                } else if payload.starts_with(b"http://ns.adobe.com/xmp/extension/\0") {
                    report.marker("Extended XMP", "Descriptive metadata");
                }
            }
            0xED => {
                report.marker("Photoshop / IPTC APP13", "Descriptive metadata");
                if contains_fbmd(payload) {
                    report.text("Meta / social identifier", "FBMD", "Meta FBMD identifier found in JPEG IPTC resources");
                }
                inspect_text_blob("IPTC / Photoshop", payload, &mut report);
            }
            0xEB => {
                if contains_jumbf(payload) { report.c2pa("JPEG APP11"); }
            }
            0xFE => report.text("Comment", "JPEG comment", &String::from_utf8_lossy(payload)),
            _ => {}
        }
        pos = end;
    }

    Ok(report)
}

fn inspect_png(input: &[u8]) -> Result<MetadataReport, InspectError> {
    if input.len() < 20 { return Err(InspectError::Invalid); }
    let mut report = MetadataReport::new("PNG");
    let mut pos = 8usize;
    let mut saw_iend = false;

    while pos < input.len() {
        if input.len() - pos < 12 { return Err(InspectError::Invalid); }
        let len = u32::from_be_bytes(input[pos..pos + 4].try_into().map_err(|_| InspectError::Invalid)?) as usize;
        if len > 64 * 1024 * 1024 { return Err(InspectError::LimitExceeded); }
        let end = pos.checked_add(12).and_then(|n| n.checked_add(len)).ok_or(InspectError::LimitExceeded)?;
        if end > input.len() { return Err(InspectError::Invalid); }
        let kind = &input[pos + 4..pos + 8];
        let payload = &input[pos + 8..pos + 8 + len];

        match kind {
            b"tEXt" => parse_png_text(payload, &mut report),
            b"zTXt" => parse_png_ztxt(payload, &mut report)?,
            b"iTXt" => parse_png_itxt(payload, &mut report)?,
            b"eXIf" => {
                report.marker("EXIF chunk", "Camera metadata");
                inspect_tiff(payload, &mut report);
            }
            b"caBX" => report.c2pa("PNG caBX chunk"),
            _ => {}
        }

        if kind == b"IEND" { saw_iend = true; if end != input.len() { return Err(InspectError::Invalid); } break; }
        pos = end;
    }
    if !saw_iend { return Err(InspectError::Invalid); }
    Ok(report)
}

fn parse_png_text(payload: &[u8], report: &mut MetadataReport) {
    if let Some(split) = payload.iter().position(|b| *b == 0) {
        let key = String::from_utf8_lossy(&payload[..split]);
        let value = String::from_utf8_lossy(&payload[split + 1..]);
        report.text("PNG text metadata", key.trim(), &value);
    }
}

fn parse_png_ztxt(payload: &[u8], report: &mut MetadataReport) -> Result<(), InspectError> {
    let split = payload.iter().position(|b| *b == 0).ok_or(InspectError::Invalid)?;
    if payload.get(split + 1) != Some(&0) { return Err(InspectError::Invalid); }
    let key = String::from_utf8_lossy(&payload[..split]);
    let mut decoded = Vec::new();
    ZlibDecoder::new(&payload[split + 2..]).take(8 * 1024 * 1024).read_to_end(&mut decoded)
        .map_err(|_| InspectError::Invalid)?;
    report.text("PNG compressed text metadata", key.trim(), &String::from_utf8_lossy(&decoded));
    Ok(())
}

fn parse_png_itxt(payload: &[u8], report: &mut MetadataReport) -> Result<(), InspectError> {
    let keyword_end = payload.iter().position(|b| *b == 0).ok_or(InspectError::Invalid)?;
    let keyword = String::from_utf8_lossy(&payload[..keyword_end]);
    let flag = *payload.get(keyword_end + 1).ok_or(InspectError::Invalid)?;
    let method = *payload.get(keyword_end + 2).ok_or(InspectError::Invalid)?;
    if flag > 1 || method != 0 { return Err(InspectError::Invalid); }
    let rest = &payload[keyword_end + 3..];
    let lang_end = rest.iter().position(|b| *b == 0).ok_or(InspectError::Invalid)?;
    let after_lang = &rest[lang_end + 1..];
    let translated_end = after_lang.iter().position(|b| *b == 0).ok_or(InspectError::Invalid)?;
    let text_bytes = &after_lang[translated_end + 1..];

    let decoded = if flag == 1 {
        let mut out = Vec::new();
        ZlibDecoder::new(text_bytes).take(8 * 1024 * 1024).read_to_end(&mut out)
            .map_err(|_| InspectError::Invalid)?;
        out
    } else {
        text_bytes.to_vec()
    };
    report.text("PNG international text metadata", keyword.trim(), &String::from_utf8_lossy(&decoded));
    Ok(())
}

fn inspect_webp(input: &[u8]) -> Result<MetadataReport, InspectError> {
    if input.len() < 12 { return Err(InspectError::Invalid); }
    let declared = u32::from_le_bytes(input[4..8].try_into().map_err(|_| InspectError::Invalid)?) as usize;
    if declared.checked_add(8) != Some(input.len()) { return Err(InspectError::Invalid); }
    let mut report = MetadataReport::new("WebP");
    let mut pos = 12usize;

    while pos < input.len() {
        if input.len() - pos < 8 { return Err(InspectError::Invalid); }
        let kind = &input[pos..pos + 4];
        let len = u32::from_le_bytes(input[pos + 4..pos + 8].try_into().map_err(|_| InspectError::Invalid)?) as usize;
        if len > 64 * 1024 * 1024 { return Err(InspectError::LimitExceeded); }
        let start = pos + 8;
        let end = start.checked_add(len).ok_or(InspectError::LimitExceeded)?;
        let padded = end.checked_add(len & 1).ok_or(InspectError::LimitExceeded)?;
        if padded > input.len() { return Err(InspectError::Invalid); }
        let payload = &input[start..end];

        match kind {
            b"EXIF" => {
                report.marker("EXIF chunk", "Camera metadata");
                inspect_tiff(payload.strip_prefix(b"Exif\0\0").unwrap_or(payload), &mut report);
            }
            b"XMP " => {
                report.marker("XMP chunk", "Descriptive metadata");
                inspect_text_blob("XMP", payload, &mut report);
            }
            b"IPTC" => {
                report.marker("IPTC chunk", "Descriptive metadata");
                if contains_fbmd(payload) {
                    report.text("Meta / social identifier", "FBMD", "Meta FBMD identifier found in WebP IPTC data");
                }
                inspect_text_blob("IPTC", payload, &mut report);
            }
            b"C2PA" | b"JUMB" | b"JUMBF" => report.c2pa("WebP provenance chunk"),
            _ => {}
        }
        pos = padded;
    }
    Ok(report)
}

fn is_bmff(input: &[u8]) -> bool {
    input.len() >= 12 && &input[4..8] == b"ftyp"
}

fn inspect_bmff(input: &[u8]) -> Result<MetadataReport, InspectError> {
    if !is_bmff(input) { return Err(InspectError::Invalid); }
    let mut report = MetadataReport::new("ISO Base Media (MP4/MOV family)");
    scan_bmff_boxes(input, 0, &mut report)?;
    Ok(report)
}

fn scan_bmff_boxes(data: &[u8], depth: usize, report: &mut MetadataReport) -> Result<(), InspectError> {
    if depth > 16 { return Err(InspectError::LimitExceeded); }
    let mut pos = 0usize;
    while pos < data.len() {
        if data.len() - pos < 8 { return Err(InspectError::Invalid); }
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().map_err(|_| InspectError::Invalid)?);
        let kind = &data[pos + 4..pos + 8];
        let (header, size) = if size32 == 1 {
            if data.len() - pos < 16 { return Err(InspectError::Invalid); }
            (16usize, usize::try_from(u64::from_be_bytes(data[pos + 8..pos + 16].try_into().map_err(|_| InspectError::Invalid)?)).map_err(|_| InspectError::LimitExceeded)?)
        } else if size32 == 0 {
            (8usize, data.len() - pos)
        } else {
            (8usize, size32 as usize)
        };
        if size < header { return Err(InspectError::Invalid); }
        let end = pos.checked_add(size).ok_or(InspectError::LimitExceeded)?;
        if end > data.len() { return Err(InspectError::Invalid); }
        let payload = &data[pos + header..end];

        match kind {
            b"udta" | b"ilst" => {
                report.marker("QuickTime user metadata", "QuickTime metadata");
                inspect_text_blob("QuickTime metadata", payload, report);
                if kind == b"udta" { scan_bmff_boxes(payload, depth + 1, report)?; }
            }
            b"meta" => {
                if payload.len() < 4 { return Err(InspectError::Invalid); }
                scan_bmff_boxes(&payload[4..], depth + 1, report)?;
            }
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"dinf" | b"edts" | b"mvex" | b"moof" | b"traf" | b"mfra" => {
                scan_bmff_boxes(payload, depth + 1, report)?;
            }
            b"uuid" if payload.len() >= 16 && (contains_jumbf(payload) || find_ascii(payload, b"c2pa")) => {
                report.c2pa("ISO-BMFF UUID box");
            }
            _ => {}
        }
        pos = end;
    }
    Ok(())
}

fn tiff_u16(data: &[u8], pos: usize, little: bool) -> Option<u16> {
    let value: [u8; 2] = data.get(pos..pos.checked_add(2)?)?.try_into().ok()?;
    Some(if little { u16::from_le_bytes(value) } else { u16::from_be_bytes(value) })
}

fn tiff_u32(data: &[u8], pos: usize, little: bool) -> Option<u32> {
    let value: [u8; 4] = data.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
    Some(if little { u32::from_le_bytes(value) } else { u32::from_be_bytes(value) })
}

/// Inspect a TIFF IFD and return its EXIF-sub-IFD pointer, if present.
fn inspect_tiff_ifd(
    data: &[u8],
    offset: usize,
    little: bool,
    report: &mut MetadataReport,
) -> Option<usize> {
    let count = tiff_u16(data, offset, little)? as usize;
    if count > 4096 {
        return None;
    }
    let entries_start = offset.checked_add(2)?;
    let entries_bytes = count.checked_mul(12)?;
    let entries_end = entries_start.checked_add(entries_bytes)?;
    let directory_end = entries_end.checked_add(4)?;
    if directory_end > data.len() {
        return None;
    }

    let mut exif_ifd_offset = None;
    for index in 0..count {
        let entry = entries_start.checked_add(index.checked_mul(12)?)?;
        let tag = tiff_u16(data, entry, little)?;
        let field_type = tiff_u16(data, entry + 2, little)?;
        let value_count = tiff_u32(data, entry + 4, little)? as usize;

        if tag == 0x8769 && field_type == 4 && value_count == 1 {
            exif_ifd_offset = tiff_u32(data, entry + 8, little).map(|value| value as usize);
            continue;
        }
        if field_type != 2 || value_count == 0 || value_count > 8192 {
            continue;
        }
        let value_offset = if value_count <= 4 {
            entry + 8
        } else {
            let Some(value_offset) = tiff_u32(data, entry + 8, little).map(|value| value as usize) else {
                continue;
            };
            value_offset
        };
        let Some(value) = value_offset.checked_add(value_count)
            .and_then(|end| data.get(value_offset..end))
        else {
            continue;
        };
        let text = String::from_utf8_lossy(value);
        match tag {
            0x010E => report.text("EXIF description", "ImageDescription", &text),
            0x010F => report.text("EXIF camera identity", "Make", &text),
            0x0110 => report.text("EXIF camera identity", "Model", &text),
            0x0131 => report.text("EXIF software", "Software", &text),
            0x0132 => report.text("EXIF capture time", "DateTime", &text),
            0x013B => report.text("EXIF creator", "Artist", &text),
            0x8298 => report.text("EXIF copyright", "Copyright", &text),
            0xA420 => report.text("EXIF image identifier", "ImageUniqueID", &text),
            0xA430 => report.text("EXIF owner", "OwnerName", &text),
            0xA431 => report.text("EXIF camera identity", "BodySerialNumber", &text),
            0xA433 => report.text("EXIF lens identity", "LensMake", &text),
            0xA434 => report.text("EXIF lens identity", "LensModel", &text),
            0xA435 => report.text("EXIF lens identity", "LensSerialNumber", &text),
            _ => {}
        }
    }
    exif_ifd_offset
}

fn inspect_tiff(data: &[u8], report: &mut MetadataReport) {
    if data.len() < 8 {
        return;
    }
    let little = &data[..2] == b"II";
    if !little && &data[..2] != b"MM" {
        return;
    }
    if tiff_u16(data, 2, little) != Some(42) {
        return;
    }
    let Some(root_ifd_offset) = tiff_u32(data, 4, little).map(|value| value as usize) else {
        return;
    };
    if root_ifd_offset < 8 || root_ifd_offset >= data.len() {
        return;
    }
    if let Some(exif_ifd_offset) = inspect_tiff_ifd(data, root_ifd_offset, little, report)
        && exif_ifd_offset >= 8
        && exif_ifd_offset < data.len()
        && exif_ifd_offset != root_ifd_offset
    {
        let _ = inspect_tiff_ifd(data, exif_ifd_offset, little, report);
    }
}

fn inspect_text_blob(group: &str, data: &[u8], report: &mut MetadataReport) {
    let text = String::from_utf8_lossy(data);
    for (key, value) in extract_named_values(&text) {
        report.text(group, &key, &value);
    }

    // Package identifiers can occur in vendor-specific XMP/IPTC fields whose
    // property names are not in our standard named-value list.
    for (platform, package_ids) in SOCIAL_PACKAGE_IDS {
        if package_ids.iter().any(|package_id| find_ascii(data, package_id.as_bytes())) {
            report.platform_marker(platform, group);
        }
    }

    if contains_fbmd(data) {
        report.text("Meta / social identifier", "FBMD", "FBMD marker detected in metadata payload");
    }
}

const SOCIAL_PACKAGE_IDS: &[(&str, &[&str])] = &[
    ("Facebook", &["com.facebook.katana", "com.facebook.orca", "com.facebook.lite"]),
    ("Instagram", &["com.instagram.android", "com.instagram.barcelona"]),
    ("WhatsApp", &["com.whatsapp", "com.whatsapp.w4b"]),
    ("TikTok", &["com.zhiliaoapp.musically", "com.ss.android.ugc.trill"]),
    ("X / Twitter", &["com.twitter.android", "com.twitter.android.lite"]),
    ("Snapchat", &["com.snapchat.android"]),
    ("Telegram", &["org.telegram.messenger"]),
    ("Signal", &["org.thoughtcrime.securesms"]),
    ("Reddit", &["com.reddit.frontpage"]),
    ("Pinterest", &["com.pinterest"]),
    ("LinkedIn", &["com.linkedin.android"]),
    ("YouTube", &["com.google.android.youtube"]),
    ("Discord", &["com.discord"]),
    ("Twitch", &["tv.twitch.android.app"]),
    ("Bluesky", &["xyz.blueskyweb.app"]),
    ("Mastodon", &["org.joinmastodon.android"]),
];

fn classify_social_platforms(key: &str, value: &str) -> Vec<&'static str> {
    let mut matches = Vec::new();
    let key_lower = key.trim().to_ascii_lowercase();
    let value_lower = value.to_ascii_lowercase();

    if key_lower == "fbmd" {
        matches.push("Facebook");
    }

    for (platform, package_ids) in SOCIAL_PACKAGE_IDS {
        if package_ids.iter().any(|package_id| value_lower.contains(*package_id)) {
            matches.push(*platform);
        }
    }

    // App names are only trusted in software/creator/encoder fields. A caption
    // or arbitrary comment mentioning a social network is not an app signature.
    let app_identity_field = matches!(
        key_lower.as_str(),
        "software" | "creatortool" | "creator" | "encoder" |
        "encodername" | "application" | "applicationname" |
        "handlername" | "app" | "appname" | "producer"
    );
    if app_identity_field {
        let candidates: &[(&str, &str)] = &[
            ("facebook", "Facebook"),
            ("instagram", "Instagram"),
            ("whatsapp", "WhatsApp"),
            ("tiktok", "TikTok"),
            ("twitter", "X / Twitter"),
            ("threads", "Threads"),
            ("snapchat", "Snapchat"),
            ("telegram", "Telegram"),
            ("signal", "Signal"),
            ("reddit", "Reddit"),
            ("pinterest", "Pinterest"),
            ("linkedin", "LinkedIn"),
            ("youtube", "YouTube"),
            ("discord", "Discord"),
            ("twitch", "Twitch"),
            ("bluesky", "Bluesky"),
            ("mastodon", "Mastodon"),
        ];
        for (name, platform) in candidates {
            let spaced = format!("{name} ");
            let slashed = format!("{name}/");
            let underscored = format!("{name}_");
            if value_lower == *name
                || value_lower.starts_with(spaced.as_str())
                || value_lower.starts_with(slashed.as_str())
                || value_lower.starts_with(underscored.as_str())
            {
                matches.push(*platform);
            }
        }
        if value_lower == "x for android" || value_lower == "x for ios"
            || value_lower.starts_with("x for android ")
            || value_lower.starts_with("x for ios ")
        {
            matches.push("X / Twitter");
        }
    }

    matches.sort_unstable();
    matches.dedup();
    matches
}

fn extract_named_values(text: &str) -> Vec<(String, String)> {
    const KEYS: &[&str] = &[
        "Software", "CreatorTool", "Creator", "Encoder", "EncoderName",
        "Application", "ApplicationName", "HandlerName", "App", "AppName",
        "Producer", "prompt", "negative_prompt", "workflow", "model",
        "model_name", "model_hash", "checkpoint", "parameters", "sampler",
        "cfg_scale", "steps", "seed", "scheduler", "DigitalSourceType",
        "c2pa", "ContentCredentials",
    ];
    let lower = text.to_ascii_lowercase();
    let mut values = Vec::new();
    for key in KEYS {
        let key_lower = key.to_ascii_lowercase();
        let mut from = 0usize;
        while let Some(found) = lower[from..].find(&key_lower) {
            let start = from + found;
            let mut value_start = start + key.len();
            let bytes = text.as_bytes();
            while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() { value_start += 1; }
            if value_start < bytes.len() && bytes[value_start] == b'=' {
                value_start += 1;
                while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() { value_start += 1; }
            } else if value_start < bytes.len() && bytes[value_start] == b'>' {
                value_start += 1;
            } else {
                from = start + key.len();
                continue;
            }
            if value_start >= bytes.len() { break; }
            let quote = if bytes[value_start] == b'"' || bytes[value_start] == b'\'' { Some(bytes[value_start]) } else { None };
            if quote.is_some() { value_start += 1; }
            let value_end = if let Some(q) = quote {
                bytes[value_start..].iter().position(|b| *b == q).map(|i| value_start + i)
            } else {
                bytes[value_start..].iter().position(|b| *b == b'<' || *b == b'\0').map(|i| value_start + i)
            };
            if let Some(end) = value_end {
                let value = text[value_start..end].trim();
                if !value.is_empty() && value.len() <= 8192 {
                    values.push(((*key).to_string(), value.to_string()));
                }
            }
            from = start + key.len();
        }
    }
    values
}

fn contains_jumbf(payload: &[u8]) -> bool {
    find_ascii(payload, b"jumb") || find_ascii(payload, b"jumbf")
}

fn contains_fbmd(payload: &[u8]) -> bool {
    let mut from = 0usize;
    while let Some(found) = payload[from..].windows(4).position(|w| w == b"FBMD") {
        let start = from + found + 4;
        let tail = &payload[start..];
        let hex_count = tail.iter().take_while(|b| b.is_ascii_hexdigit()).count();
        if hex_count >= 6 { return true; }
        from = start;
        if from >= payload.len() { break; }
    }
    false
}

fn find_ascii(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

fn read_be_u16(data: &[u8], pos: usize) -> Result<u16, InspectError> {
    let bytes = data.get(pos..pos + 2).ok_or(InspectError::Invalid)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn png_chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(kind);
        body.extend_from_slice(payload);
        let mut out = Vec::new();
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(&png_crc32(&body).to_be_bytes());
        out
    }

    fn png_crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in bytes {
            crc ^= *byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    #[test]
    fn detects_ai_image_generation_prompt_and_workflow_in_jpeg_xmp() {
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(jpeg_segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><prompt>red fox in snow</prompt><CreatorTool>ComfyUI</CreatorTool><workflow>graph nodes</workflow></x:xmpmeta>"));
        jpeg.extend(jpeg_segment(0xDA, b"scan"));
        jpeg.extend_from_slice(b"pixels\xFF\xD9");
        let report = inspect(&jpeg).unwrap();
        assert!(report.findings.iter().any(|f| f.ai_evidence.iter().any(|a| a.kind == AiEvidenceKind::Prompt)));
        assert!(report.findings.iter().any(|f| f.ai_evidence.iter().any(|a| a.kind == AiEvidenceKind::Generator)));
        assert!(report.findings.iter().any(|f| f.ai_evidence.iter().any(|a| a.kind == AiEvidenceKind::Workflow)));
    }

    #[test]
    fn recognizes_social_app_markers_in_metadata_fields_and_package_ids() {
        let mut report = MetadataReport::new("JPEG");
        report.text("XMP", "CreatorTool", "Instagram 321.0");
        report.text("XMP", "Software", "com.whatsapp");
        inspect_text_blob(
            "XMP",
            b"<xmp:vendorApp>com.twitter.android</xmp:vendorApp><xmp:sender>com.snapchat.android</xmp:sender>",
            &mut report,
        );

        let detected: Vec<&str> = report.findings.iter()
            .filter(|finding| finding.group == "Social platform metadata")
            .map(|finding| finding.key.as_str())
            .collect();
        assert!(detected.contains(&"Instagram app marker"));
        assert!(detected.contains(&"WhatsApp app marker"));
        assert!(detected.contains(&"X / Twitter app marker"));
        assert!(detected.contains(&"Snapchat app marker"));
    }

    #[test]
    fn social_names_in_captions_are_not_treated_as_app_signatures() {
        let mut report = MetadataReport::new("JPEG");
        report.text("Comment", "Comment", "I posted this photo on Instagram and X.");
        report.text("XMP", "Software", "X");
        assert!(!report.findings.iter().any(|finding| {
            finding.group == "Social platform metadata"
        }));
    }

    #[test]
    fn fbmd_is_reported_as_facebook_platform_metadata() {
        let mut report = MetadataReport::new("JPEG");
        report.text("Meta / social identifier", "FBMD", "FBMD marker detected");
        assert!(report.findings.iter().any(|finding| {
            finding.group == "Social platform metadata" && finding.key == "Facebook app marker"
        }));
    }

    #[test]
    fn detects_content_credentials_as_a_separate_finding() {
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(jpeg_segment(0xEB, b"JP\0\x01jumbC2PA manifest"));
        jpeg.extend(jpeg_segment(0xDA, b"scan"));
        jpeg.extend_from_slice(b"pixels\xFF\xD9");
        let report = inspect(&jpeg).unwrap();
        assert!(report.findings.iter().any(|f| f.content_credentials));
    }

    #[test]
    fn detects_png_parameters_and_comfy_workflow() {
        let mut png = b"\x89PNG\r\n\x1A\n".to_vec();
        png.extend(png_chunk(b"IHDR", &[0; 13]));
        png.extend(png_chunk(b"tEXt", b"parameters\0Steps: 30, Sampler: Euler, CFG scale: 7, Seed: 123"));
        png.extend(png_chunk(b"tEXt", b"Software\0ComfyUI"));
        png.extend(png_chunk(b"caBX", b"JUMBF"));
        png.extend(png_chunk(b"IDAT", b"pixels"));
        png.extend(png_chunk(b"IEND", b""));
        let report = inspect(&png).unwrap();
        assert!(report.findings.iter().any(|f| f.ai_evidence.iter().any(|a| a.kind == AiEvidenceKind::Prompt)));
        assert!(report.findings.iter().any(|f| f.ai_evidence.iter().any(|a| a.kind == AiEvidenceKind::Generator)));
        assert!(report.findings.iter().any(|f| f.content_credentials));
    }

    #[test]
    fn does_not_classify_generic_description_as_ai_generation() {
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(jpeg_segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0<Description>a scenic landscape</Description>"));
        jpeg.extend(jpeg_segment(0xDA, b"scan"));
        jpeg.extend_from_slice(b"pixels\xFF\xD9");
        let report = inspect(&jpeg).unwrap();
        assert!(!report.findings.iter().any(|f| !f.ai_evidence.is_empty()));
    }
    #[test]
    fn reads_pdf_info_fields_and_marks_compressed_streams_incomplete() {
        let pdf = b"%PDF-1.7\n1 0 obj << /Title (A private title) /Author (Private Author) /CreationDate (D:20261217093000) /Filter /FlateDecode >> endobj\n%%EOF";
        let report = inspect(pdf).unwrap();
        assert!(report.findings.iter().any(|field| field.key == "Author" && field.value == "Private Author"));
        assert!(report.findings.iter().any(|field| field.key == "Title" && field.value == "A private title"));
        assert!(!report.inspection_complete);
    }

    #[test]
    fn reads_tiff_camera_make_from_raw_ifd() {
        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x010Fu16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&6u32.to_le_bytes());
        tiff.extend_from_slice(&26u32.to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(b"Nikon\0");
        let report = inspect(&tiff).unwrap();
        assert!(report.findings.iter().any(|field| field.key == "Make" && field.value == "Nikon"));
    }

    #[test]
    fn reads_id3_audio_tags() {
        let mut mp3 = vec![b'I', b'D', b'3', 3, 0, 0, 0, 0, 0, 15];
        mp3.extend_from_slice(b"TIT2");
        mp3.extend_from_slice(&5u32.to_be_bytes());
        mp3.extend_from_slice(&[0, 0]); // frame flags
        mp3.push(0); // ISO-8859-1 encoding
        mp3.extend_from_slice(b"Song");
        mp3.extend_from_slice(b"FRAME");
        let report = inspect(&mp3).unwrap();
        assert!(report.findings.iter().any(|field| field.key == "TIT2" && field.value == "Song"));
    }

    #[test]
    fn reads_flac_vorbis_comments() {
        let mut flac = b"fLaC".to_vec();
        flac.extend_from_slice(&[0, 0, 0, 34]);
        flac.extend(std::iter::repeat_n(0u8, 34));
        let mut comment = Vec::new();
        comment.extend_from_slice(&3u32.to_le_bytes());
        comment.extend_from_slice(b"app");
        comment.extend_from_slice(&1u32.to_le_bytes());
        let value = b"ARTIST=User";
        comment.extend_from_slice(&(value.len() as u32).to_le_bytes());
        comment.extend_from_slice(value);
        flac.extend_from_slice(&[0x84, 0, 0, comment.len() as u8]);
        flac.extend_from_slice(&comment);
        flac.extend_from_slice(b"AUDIO");
        let report = inspect(&flac).unwrap();
        assert!(report.findings.iter().any(|field| field.key == "ARTIST" && field.value == "User"));
    }

}
