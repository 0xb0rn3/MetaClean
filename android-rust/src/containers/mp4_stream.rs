//! Bounded-memory ISO BMFF / MP4 rewrite path.
//!
//! Media payload boxes are copied in fixed-size chunks. Only box headers and
//! small metadata markers are inspected in memory, so large video files do
//! not need to be mapped or materialized into one giant output Vec.

use std::io::{self, Read, Seek, SeekFrom, Write};

use super::{mp4, ContainerError};

const XMP_UUID: [u8; 16] = [
    0xBE, 0x7A, 0xCF, 0xCB, 0x97, 0xA9, 0x42, 0xE8,
    0x9C, 0x71, 0x99, 0x94, 0x91, 0xE3, 0xAF, 0xAC,
];
const DRM_MARKERS: [&[u8; 4]; 7] = [b"pssh", b"sinf", b"schm", b"tenc", b"senc", b"encv", b"enca"];
const C2PA_UUID: [u8; 16] = [
    0xD8, 0xFE, 0xC3, 0xD6, 0x1B, 0x0E, 0x48, 0x3C,
    0x92, 0x97, 0x58, 0x28, 0x87, 0x7E, 0xC4, 0x81,
];

const COPY_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("unsupported MP4: {0}")]
    Unsupported(String),
}

#[derive(Debug, Clone, Copy)]
struct BoxHeader {
    kind: [u8; 4],
    header_len: u64,
    box_len: u64,
    large_size: bool,
    size_to_end: bool,
}

fn read_box_header<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    remaining: u64,
) -> Result<BoxHeader, StreamError> {
    if remaining < 8 {
        return Err(ContainerError::Invalid.into());
    }

    reader.seek(SeekFrom::Start(offset))?;
    let mut base = [0u8; 8];
    reader.read_exact(&mut base)?;

    let size32 = u32::from_be_bytes(base[..4].try_into().map_err(|_| ContainerError::Invalid)?);
    let kind: [u8; 4] = base[4..8].try_into().map_err(|_| ContainerError::Invalid)?;

    let (header_len, box_len, large_size, size_to_end) = match size32 {
        0 => (8, remaining, false, true),
        1 => {
            if remaining < 16 {
                return Err(ContainerError::Invalid.into());
            }
            let mut extended = [0u8; 8];
            reader.read_exact(&mut extended)?;
            (
                16,
                u64::from_be_bytes(extended),
                true,
                false,
            )
        }
        value => (8, u64::from(value), false, false),
    };

    if box_len < header_len || box_len > remaining {
        return Err(ContainerError::Invalid.into());
    }

    Ok(BoxHeader {
        kind,
        header_len,
        box_len,
        large_size,
        size_to_end,
    })
}

fn copy_region<R: Read + Seek, W: Write>(
    reader: &mut R,
    offset: u64,
    length: u64,
    writer: &mut W,
) -> Result<(), StreamError> {
    reader.seek(SeekFrom::Start(offset))?;
    let mut remaining = length;
    let mut buffer = [0u8; COPY_BUFFER_BYTES];

    while remaining > 0 {
        let chunk_len = usize::try_from(remaining.min(buffer.len() as u64))
            .map_err(|_| ContainerError::LimitExceeded)?;
        reader.read_exact(&mut buffer[..chunk_len])?;
        writer.write_all(&buffer[..chunk_len])?;
        remaining -= chunk_len as u64;
    }
    Ok(())
}

fn is_container(kind: &[u8; 4]) -> bool {
    matches!(
        kind,
        b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"dinf"
            | b"edts" | b"mvex" | b"moof" | b"traf" | b"mfra"
            | b"iprp" | b"ipco" | b"meta"
    )
}

fn is_meta_payload(kind: &[u8; 4]) -> bool {
    matches!(kind, b"ilst" | b"keys" | b"xml " | b"bxml")
}

fn has_c2pa_uuid<R: Read + Seek>(
    reader: &mut R,
    payload_offset: u64,
    payload_len: u64,
) -> Result<bool, StreamError> {
    if payload_len < C2PA_UUID.len() as u64 {
        return Ok(false);
    }
    reader.seek(SeekFrom::Start(payload_offset))?;
    let mut uuid = [0u8; 16];
    reader.read_exact(&mut uuid)?;
    Ok(uuid == C2PA_UUID)
}

fn box_payload_uuid<R: Read + Seek>(
    reader: &mut R, payload_offset: u64, payload_len: u64, uuid: &[u8; 16]
) -> Result<bool, StreamError> {
    if payload_len < 16 { return Ok(false); }
    reader.seek(SeekFrom::Start(payload_offset))?;
    let mut actual = [0u8; 16];
    reader.read_exact(&mut actual)?;
    Ok(actual == *uuid)
}

fn unsafe_reason<R: Read + Seek>(
    reader: &mut R, scope_offset: u64, scope_len: u64, depth: usize
) -> Result<Option<&'static str>, StreamError> {
    if depth > 16 { return Ok(Some("BMFF box nesting exceeds the safe parser limit")); }
    let mut source_position = 0u64;
    while source_position < scope_len {
        let remaining = scope_len - source_position;
        let box_offset = scope_offset.checked_add(source_position).ok_or(ContainerError::LimitExceeded)?;
        let header = read_box_header(reader, box_offset, remaining)?;
        let payload_len = header.box_len - header.header_len;
        let payload_offset = box_offset.checked_add(header.header_len).ok_or(ContainerError::LimitExceeded)?;
        if matches!(&header.kind, b"moof" | b"mfra" | b"mvex" | b"tfhd" | b"trun" | b"trex") {
            return Ok(Some("fragmented MP4 is not safely supported"));
        }
        if DRM_MARKERS.iter().any(|marker| marker.as_slice() == header.kind) {
            return Ok(Some("DRM-protected MP4 is not supported"));
        }
        if header.kind == *b"stsd" {
            const MAX_STSD_SCAN: u64 = 16 * 1024 * 1024;
            if payload_len > MAX_STSD_SCAN { return Ok(Some("sample-description box exceeds the safe inspection limit")); }
            let mut payload = vec![0u8; usize::try_from(payload_len).map_err(|_| ContainerError::LimitExceeded)?];
            reader.seek(SeekFrom::Start(payload_offset))?;
            reader.read_exact(&mut payload)?;
            if DRM_MARKERS.iter().any(|marker| payload.windows(4).any(|part| part == marker.as_slice())) {
                return Ok(Some("encrypted sample descriptions are not supported"));
            }
        }
        if header.kind == *b"meta" {
            if payload_len < 4 { return Err(ContainerError::Invalid.into()); }
            if let Some(reason) = unsafe_reason(reader, payload_offset + 4, payload_len - 4, depth + 1)? { return Ok(Some(reason)); }
        } else if is_container(&header.kind)
            && let Some(reason) = unsafe_reason(reader, payload_offset, payload_len, depth + 1)?
        {
            return Ok(Some(reason));
        }
        source_position = source_position.checked_add(header.box_len).ok_or(ContainerError::LimitExceeded)?;
    }
    Ok(None)
}

fn write_free_box<W: Write>(writer: &mut W, header: BoxHeader) -> Result<(), StreamError> {
    // Replacing metadata with a same-size free box keeps every later mdat
    // offset stable, including stco/co64 indexes in files with moov before mdat.
    if header.large_size {
        writer.write_all(&1u32.to_be_bytes())?;
        writer.write_all(b"free")?;
        writer.write_all(&header.box_len.to_be_bytes())?;
    } else if header.size_to_end {
        writer.write_all(&0u32.to_be_bytes())?;
        writer.write_all(b"free")?;
    } else {
        let size = u32::try_from(header.box_len).map_err(|_| ContainerError::LimitExceeded)?;
        writer.write_all(&size.to_be_bytes())?;
        writer.write_all(b"free")?;
    }

    let mut remaining = header.box_len.saturating_sub(header.header_len);
    let zeroes = [0u8; COPY_BUFFER_BYTES];
    while remaining > 0 {
        let chunk_len = usize::try_from(remaining.min(zeroes.len() as u64))
            .map_err(|_| ContainerError::LimitExceeded)?;
        writer.write_all(&zeroes[..chunk_len])?;
        remaining -= chunk_len as u64;
    }
    Ok(())
}

fn write_placeholder_header<W: Write>(writer: &mut W, header: BoxHeader) -> Result<(), StreamError> {
    if header.large_size {
        writer.write_all(&1u32.to_be_bytes())?;
        writer.write_all(&header.kind)?;
        writer.write_all(&0u64.to_be_bytes())?;
    } else {
        writer.write_all(&0u32.to_be_bytes())?;
        writer.write_all(&header.kind)?;
    }
    Ok(())
}

fn patch_box_size<W: Write + Seek>(
    writer: &mut W,
    output_offset: u64,
    header: BoxHeader,
    rewritten_size: u64,
) -> Result<(), StreamError> {
    if header.size_to_end {
        // A zero-sized BMFF box extends to the end of its enclosing scope.
        // That property remains true after child boxes have been removed.
        return Ok(());
    }

    writer.seek(SeekFrom::Start(output_offset))?;
    if header.large_size {
        writer.write_all(&1u32.to_be_bytes())?;
        writer.write_all(&header.kind)?;
        writer.write_all(&rewritten_size.to_be_bytes())?;
    } else {
        let size = u32::try_from(rewritten_size).map_err(|_| ContainerError::LimitExceeded)?;
        writer.write_all(&size.to_be_bytes())?;
        writer.write_all(&header.kind)?;
    }
    writer.seek(SeekFrom::End(0))?;
    Ok(())
}

fn rewrite_scope<R: Read + Seek, W: Write + Seek>(
    reader: &mut R,
    scope_offset: u64,
    scope_len: u64,
    writer: &mut W,
    depth: usize,
    in_meta: bool,
    remove_c2pa: bool,
) -> Result<(u64, usize), StreamError> {
    if depth > 16 {
        return Err(ContainerError::LimitExceeded.into());
    }

    let output_start = writer.seek(SeekFrom::End(0))?;
    let mut source_position = 0u64;
    let mut removed = 0usize;

    while source_position < scope_len {
        let remaining = scope_len - source_position;
        let source_box_offset = scope_offset
            .checked_add(source_position)
            .ok_or(ContainerError::LimitExceeded)?;
        let header = read_box_header(reader, source_box_offset, remaining)?;
        let payload_len = header.box_len - header.header_len;
        let payload_offset = source_box_offset
            .checked_add(header.header_len)
            .ok_or(ContainerError::LimitExceeded)?;

        let remove_box = header.kind == *b"udta"
            || (in_meta && is_meta_payload(&header.kind))
            || (header.kind == *b"uuid" && box_payload_uuid(reader, payload_offset, payload_len, &XMP_UUID)?)
            || (remove_c2pa && header.kind == *b"uuid" && has_c2pa_uuid(reader, payload_offset, payload_len)?);

        if remove_box {
            write_free_box(writer, header)?;
            removed = removed.saturating_add(1);
            source_position = source_position
                .checked_add(header.box_len)
                .ok_or(ContainerError::LimitExceeded)?;
            continue;
        }

        if is_container(&header.kind) {
            let output_box_offset = writer.seek(SeekFrom::End(0))?;
            write_placeholder_header(writer, header)?;

            // ISO BMFF meta is a FullBox: preserve its four-byte version/flags
            // prefix, then parse the remaining child boxes.
            let prefix_len = if header.kind == *b"meta" { 4u64 } else { 0u64 };
            if payload_len < prefix_len {
                return Err(ContainerError::Invalid.into());
            }
            if prefix_len > 0 {
                copy_region(reader, payload_offset, prefix_len, writer)?;
            }

            let child_offset = payload_offset
                .checked_add(prefix_len)
                .ok_or(ContainerError::LimitExceeded)?;
            let child_len = payload_len - prefix_len;
            let (child_written, child_removed) = rewrite_scope(
                reader,
                child_offset,
                child_len,
                writer,
                depth + 1,
                header.kind == *b"meta",
                remove_c2pa,
            )?;
            removed = removed.saturating_add(child_removed);

            let rewritten_size = header
                .header_len
                .checked_add(prefix_len)
                .and_then(|value| value.checked_add(child_written))
                .ok_or(ContainerError::LimitExceeded)?;
            patch_box_size(writer, output_box_offset, header, rewritten_size)?;
        } else {
            // Leaf boxes such as mdat are copied verbatim, without buffering
            // their potentially multi-gigabyte payloads.
            copy_region(reader, source_box_offset, header.box_len, writer)?;
        }

        source_position = source_position
            .checked_add(header.box_len)
            .ok_or(ContainerError::LimitExceeded)?;
    }

    let output_end = writer.seek(SeekFrom::End(0))?;
    Ok((output_end.saturating_sub(output_start), removed))
}

/// Rewrites an MP4/MOV stream into the supplied seekable writer.
///
/// Input and output are streamed with a fixed 64 KiB buffer. The caller should
/// create a temporary file for the destination and verify it before publish.
pub fn strip_stream<R: Read + Seek, W: Write + Seek>(
    reader: &mut R,
    input_len: u64,
    writer: &mut W,
    remove_content_credentials: bool,
) -> Result<(u64, usize), StreamError> {
    if input_len < 16 {
        return Err(ContainerError::Invalid.into());
    }

    let probe_len = usize::try_from(input_len.min(4096)).map_err(|_| ContainerError::LimitExceeded)?;
    let mut probe = vec![0u8; probe_len];
    reader.seek(SeekFrom::Start(0))?;
    reader.read_exact(&mut probe)?;
    if !mp4::is_supported_video(&probe) {
        return Err(ContainerError::Unsupported.into());
    }

    if let Some(reason) = unsafe_reason(reader, 0, input_len, 0)? {
        return Err(StreamError::Unsupported(reason.to_string()));
    }

    let output_start = writer.seek(SeekFrom::End(0))?;
    let (written, removed) = rewrite_scope(reader, 0, input_len, writer, 0, false, remove_content_credentials)?;
    let output_end = writer.seek(SeekFrom::End(0))?;
    if written != output_end.saturating_sub(output_start) || written < 8 {
        return Err(ContainerError::Invalid.into());
    }
    Ok((written, removed))
}

/// Seekable no-op writer used to re-parse and verify a completed video export.
#[derive(Default)]
pub struct NullSeekWriter {
    position: u64,
    length: u64,
}

impl Write for NullSeekWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.position = self.position.saturating_add(buffer.len() as u64);
        self.length = self.length.max(self.position);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for NullSeekWriter {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let next = match from {
            SeekFrom::Start(offset) => offset as i128,
            SeekFrom::Current(offset) => self.position as i128 + offset as i128,
            SeekFrom::End(offset) => self.length as i128 + offset as i128,
        };
        if next < 0 || next > u64::MAX as i128 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek outside output range"));
        }
        self.position = next as u64;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn box_bytes(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn c2pa_uuid_removal_remains_opt_in_in_streaming_path() {
        let ftyp = box_bytes(b"ftyp", b"isom\\0\\0\\0\\0isom");
        let mut payload = C2PA_UUID.to_vec();
        payload.extend_from_slice(b"c2pa-manifest");
        let uuid = box_bytes(b"uuid", &payload);
        let mut input = ftyp;
        input.extend(uuid);

        let mut reader = Cursor::new(input.clone());
        let mut preserve = Cursor::new(Vec::new());
        let (preserved_len, preserved_removed) =
            strip_stream(&mut reader, input.len() as u64, &mut preserve, false).unwrap();
        let preserved = preserve.into_inner();
        assert_eq!(preserved_removed, 0);
        assert_eq!(preserved_len as usize, input.len());
        assert!(preserved.windows(13).any(|window| window == b"c2pa-manifest"));

        let mut reader = Cursor::new(input.clone());
        let mut remove = Cursor::new(Vec::new());
        let (_, removed) =
            strip_stream(&mut reader, input.len() as u64, &mut remove, true).unwrap();
        assert_eq!(removed, 1);
        assert!(!remove.into_inner().windows(13).any(|window| window == b"c2pa-manifest"));
    }

    #[test]
    fn streams_large_media_payload_while_removing_nested_metadata() {
        let ftyp = box_bytes(b"ftyp", b"isom\0\0\0\0isom");
        let mdat = box_bytes(b"mdat", b"video-sample-payload");
        let udta = box_bytes(b"udta", b"private-title");
        let ilst = box_bytes(b"ilst", b"private-artist");
        let mut meta_payload = vec![0, 0, 0, 0];
        meta_payload.extend(ilst);
        let meta = box_bytes(b"meta", &meta_payload);
        let mut moov_payload = udta;
        moov_payload.extend(meta);
        let moov = box_bytes(b"moov", &moov_payload);
        let mut input = ftyp;
        input.extend(mdat);
        input.extend(moov);

        let mut reader = Cursor::new(input.clone());
        let mut output = Cursor::new(Vec::new());
        let (written, removed) = strip_stream(
            &mut reader,
            input.len() as u64,
            &mut output,
            false,
        ).unwrap();
        let output = output.into_inner();

        assert_eq!(written as usize, output.len());
        assert_eq!(written, input.len() as u64, "free-box replacement must preserve media offsets");
        assert_eq!(removed, 2);
        assert!(output.windows(20).any(|window| window == b"video-sample-payload"));
        assert!(!output.windows(13).any(|window| window == b"private-title"));
        assert!(!output.windows(14).any(|window| window == b"private-artist"));

        let mut verify_reader = Cursor::new(output);
        let mut null_writer = NullSeekWriter::default();
        let (_, residual) = strip_stream(
            &mut verify_reader,
            written,
            &mut null_writer,
            false,
        ).unwrap();
        assert_eq!(residual, 0);
    }
}
