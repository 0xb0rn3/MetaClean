//! User-controlled metadata identity profiles.
//!
//! These profiles edit descriptive EXIF identity fields in supported still
//! image containers. They do not claim to prove the actual capture device.
//! "Replace" and "Pseudonymize" produce explicitly user-supplied metadata.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::containers::{self, ContainerError};

static PROFILE_STORE_DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

/// Set a platform-owned private directory before the identity store is first used.
/// Android supplies its app-internal files directory; desktop builds use XDG/AppData.
pub fn set_profile_store_directory(path: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    PROFILE_STORE_DIRECTORY.set(path).map_err(|_| "profile storage directory was already initialized".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityField {
    Make,
    Model,
    Software,
    Creator,
    Copyright,
    Description,
    CaptureTime,
    ImageUniqueId,
    OwnerName,
    CameraSerialNumber,
    LensMake,
    LensModel,
    LensSerialNumber,
}

impl IdentityField {
    pub fn exif_tag(self) -> u16 {
        match self {
            Self::Description => 0x010E,
            Self::Make => 0x010F,
            Self::Model => 0x0110,
            Self::Software => 0x0131,
            Self::CaptureTime => 0x0132,
            Self::Creator => 0x013B,
            Self::Copyright => 0x8298,
            Self::ImageUniqueId => 0xA420,
            Self::OwnerName => 0xA430,
            Self::CameraSerialNumber => 0xA431,
            Self::LensMake => 0xA433,
            Self::LensModel => 0xA434,
            Self::LensSerialNumber => 0xA435,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Make => "Make",
            Self::Model => "Model",
            Self::Software => "Software",
            Self::Creator => "Artist",
            Self::Copyright => "Copyright",
            Self::Description => "ImageDescription",
            Self::CaptureTime => "DateTime",
            Self::ImageUniqueId => "ImageUniqueID",
            Self::OwnerName => "OwnerName",
            Self::CameraSerialNumber => "BodySerialNumber",
            Self::LensMake => "LensMake",
            Self::LensModel => "LensModel",
            Self::LensSerialNumber => "LensSerialNumber",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", content = "value", rename_all = "snake_case")]
pub enum FieldPolicy {
    /// Reinsert the value read from the source file, if the parser can read it.
    Preserve,
    /// Do not include this field in the export.
    Remove,
    /// Write a value entered by the user.
    Replace(String),
    /// Generate a stable, per-file pseudonym using the saved profile salt.
    Pseudonymize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityProfile {
    pub name: String,
    pub salt: String,
    pub fields: BTreeMap<IdentityField, FieldPolicy>,
}

impl IdentityProfile {
    pub fn privacy_clean() -> Self {
        let fields = all_fields().into_iter()
            .map(|field| (field, FieldPolicy::Remove))
            .collect();
        Self { name: "Remove camera identity".into(), salt: "metaclean-default".into(), fields }
    }

    pub fn generic_camera() -> Self {
        let mut profile = Self::privacy_clean();
        profile.name = "Generic camera identity".into();
        profile.fields.insert(IdentityField::Make, FieldPolicy::Replace("Generic Camera".into()));
        profile.fields.insert(IdentityField::Model, FieldPolicy::Replace("Digital Still Camera".into()));
        profile.fields.insert(IdentityField::Software, FieldPolicy::Replace("MetaClean Privacy Export".into()));
        profile
    }

    pub fn custom_camera(
        make: impl Into<String>,
        model: impl Into<String>,
        software: impl Into<String>,
        creator: impl Into<String>,
        copyright: impl Into<String>,
    ) -> Self {
        let mut profile = Self::privacy_clean();
        profile.name = "Custom camera identity".into();
        for (field, value) in [
            (IdentityField::Make, make.into()),
            (IdentityField::Model, model.into()),
            (IdentityField::Software, software.into()),
            (IdentityField::Creator, creator.into()),
            (IdentityField::Copyright, copyright.into()),
        ] {
            profile.fields.insert(field, if value.trim().is_empty() {
                FieldPolicy::Remove
            } else {
                FieldPolicy::Replace(value)
            });
        }
        profile
    }

    pub fn pseudonymized(salt: impl Into<String>) -> Self {
        let mut profile = Self::privacy_clean();
        profile.name = "Pseudonymous device identity".into();
        profile.salt = salt.into();
        for field in [
            IdentityField::Make,
            IdentityField::Model,
            IdentityField::ImageUniqueId,
            IdentityField::OwnerName,
            IdentityField::CameraSerialNumber,
            IdentityField::LensMake,
            IdentityField::LensModel,
            IdentityField::LensSerialNumber,
        ] {
            profile.fields.insert(field, FieldPolicy::Pseudonymize);
        }
        profile.fields.insert(IdentityField::Software, FieldPolicy::Replace("MetaClean Privacy Export".into()));
        profile
    }

    pub fn set_policy(&mut self, field: IdentityField, policy: FieldPolicy) {
        self.fields.insert(field, policy);
    }
}

impl Default for IdentityProfile {
    fn default() -> Self {
        Self::privacy_clean()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("unsupported identity rewrite for this media container")]
    UnsupportedContainer,
    #[error("identity metadata is too large for the selected container")]
    TooLarge,
    #[error("invalid metadata container while applying identity profile")]
    Invalid,
}

fn all_fields() -> [IdentityField; 13] {
    [
        IdentityField::Make,
        IdentityField::Model,
        IdentityField::Software,
        IdentityField::Creator,
        IdentityField::Copyright,
        IdentityField::Description,
        IdentityField::CaptureTime,
        IdentityField::ImageUniqueId,
        IdentityField::OwnerName,
        IdentityField::CameraSerialNumber,
        IdentityField::LensMake,
        IdentityField::LensModel,
        IdentityField::LensSerialNumber,
    ]
}

fn ascii_value(value: &str) -> Vec<u8> {
    let value = value.chars()
        .filter(|character| !character.is_control())
        .take(1024)
        .map(|character| if character.is_ascii() { character } else { '?' })
        .collect::<String>();
    let mut bytes = value.into_bytes();
    bytes.push(0);
    bytes
}

fn pseudonym(field: IdentityField, salt: &str, source_sha256: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(salt.as_bytes());
    digest.update([0]);
    digest.update(source_sha256.as_bytes());
    digest.update([0]);
    digest.update(field.key().as_bytes());
    let hash = digest.finalize();
    let code = hash[..5].iter().map(|byte| format!("{byte:02X}")).collect::<String>();
    match field {
        IdentityField::Make => "Private Camera".into(),
        IdentityField::Model => format!("MC-{code}"),
        IdentityField::Software => "MetaClean Privacy Export".into(),
        IdentityField::Creator => format!("Private-{code}"),
        IdentityField::Copyright => "All rights reserved".into(),
        IdentityField::Description => "Privacy-processed media".into(),
        IdentityField::CaptureTime => String::new(),
        IdentityField::ImageUniqueId => format!("MC-IMAGE-{code}"),
        IdentityField::OwnerName => format!("Private-{code}"),
        IdentityField::CameraSerialNumber => format!("MC-CAMERA-{code}"),
        IdentityField::LensMake => "Private Lens".into(),
        IdentityField::LensModel => format!("MC-LENS-{code}"),
        IdentityField::LensSerialNumber => format!("MC-LENS-SN-{code}"),
    }
}

fn select_values(
    original: &crate::metadata::MetadataReport,
    profile: &IdentityProfile,
    source_sha256: &str,
) -> BTreeMap<u16, Vec<u8>> {
    let mut values = BTreeMap::new();
    for field in all_fields() {
        let Some(policy) = profile.fields.get(&field) else { continue };
        let value = match policy {
            FieldPolicy::Remove => None,
            FieldPolicy::Replace(value) => Some(value.clone()),
            FieldPolicy::Pseudonymize => Some(pseudonym(field, &profile.salt, source_sha256)),
            FieldPolicy::Preserve => original.findings.iter()
                .find(|finding| finding.key.eq_ignore_ascii_case(field.key()))
                .map(|finding| finding.value.clone()),
        };
        if let Some(value) = value {
            let value = value.trim();
            if !value.is_empty() {
                values.insert(field.exif_tag(), ascii_value(value));
            }
        }
    }
    values
}

/// Build a little-endian TIFF IFD containing only user-selected identity tags.
fn write_ascii_entry(
    output: &mut Vec<u8>,
    tag: u16,
    value: &[u8],
    payload_offset: &mut usize,
    payloads: &mut Vec<Vec<u8>>,
) -> Result<(), IdentityError> {
    if value.len() > u32::MAX as usize {
        return Err(IdentityError::TooLarge);
    }
    output.extend_from_slice(&tag.to_le_bytes());
    output.extend_from_slice(&2u16.to_le_bytes()); // TIFF ASCII
    output.extend_from_slice(&(value.len() as u32).to_le_bytes());
    if value.len() <= 4 {
        let mut inline = [0u8; 4];
        inline[..value.len()].copy_from_slice(value);
        output.extend_from_slice(&inline);
    } else {
        let offset = u32::try_from(*payload_offset).map_err(|_| IdentityError::TooLarge)?;
        output.extend_from_slice(&offset.to_le_bytes());
        *payload_offset = payload_offset.checked_add(value.len()).ok_or(IdentityError::TooLarge)?;
        payloads.push(value.to_vec());
    }
    Ok(())
}

/// Emit a conventional TIFF IFD0 and (when needed) a linked EXIF IFD.
/// Camera body/lens serials, owner name and ImageUniqueID are placed in the
/// EXIF IFD as specified by EXIF rather than flattened into IFD0.
fn encode_tiff(values: &BTreeMap<u16, Vec<u8>>) -> Result<Vec<u8>, IdentityError> {
    if values.is_empty() {
        return Ok(Vec::new());
    }

    let root_tags = [0x010E, 0x010F, 0x0110, 0x0131, 0x0132, 0x013B, 0x8298];
    let exif_tags = [0xA420, 0xA430, 0xA431, 0xA433, 0xA434, 0xA435];
    let root: Vec<(&u16, &Vec<u8>)> = values.iter()
        .filter(|(tag, _)| root_tags.contains(tag))
        .collect();
    let exif: Vec<(&u16, &Vec<u8>)> = values.iter()
        .filter(|(tag, _)| exif_tags.contains(tag))
        .collect();
    if root.is_empty() && exif.is_empty() {
        return Ok(Vec::new());
    }

    let root_entry_count = root.len() + usize::from(!exif.is_empty());
    let root_ifd_size = 2usize
        .checked_add(root_entry_count.checked_mul(12).ok_or(IdentityError::TooLarge)?)
        .and_then(|size| size.checked_add(4))
        .ok_or(IdentityError::TooLarge)?;
    let root_ifd_offset = 8usize;
    let exif_ifd_offset = root_ifd_offset.checked_add(root_ifd_size).ok_or(IdentityError::TooLarge)?;
    let exif_ifd_size = if exif.is_empty() {
        0
    } else {
        2usize
            .checked_add(exif.len().checked_mul(12).ok_or(IdentityError::TooLarge)?)
            .and_then(|size| size.checked_add(4))
            .ok_or(IdentityError::TooLarge)?
    };
    let mut payload_offset = exif_ifd_offset.checked_add(exif_ifd_size).ok_or(IdentityError::TooLarge)?;
    let payload_capacity = values.values().map(Vec::len).sum::<usize>();
    let mut output = Vec::with_capacity(payload_offset.saturating_add(payload_capacity));
    let mut payloads = Vec::new();

    // TIFF header: little endian, magic 42, IFD0 at byte 8.
    output.extend_from_slice(b"II");
    output.extend_from_slice(&42u16.to_le_bytes());
    output.extend_from_slice(&(root_ifd_offset as u32).to_le_bytes());

    output.extend_from_slice(&u16::try_from(root_entry_count)
        .map_err(|_| IdentityError::TooLarge)?.to_le_bytes());
    for (tag, value) in &root {
        write_ascii_entry(&mut output, **tag, value, &mut payload_offset, &mut payloads)?;
    }
    if !exif.is_empty() {
        let pointer = u32::try_from(exif_ifd_offset).map_err(|_| IdentityError::TooLarge)?;
        output.extend_from_slice(&0x8769u16.to_le_bytes()); // ExifIFDPointer
        output.extend_from_slice(&4u16.to_le_bytes()); // LONG
        output.extend_from_slice(&1u32.to_le_bytes());
        output.extend_from_slice(&pointer.to_le_bytes());
    }
    output.extend_from_slice(&0u32.to_le_bytes()); // next IFD0

    if !exif.is_empty() {
        output.extend_from_slice(&u16::try_from(exif.len())
            .map_err(|_| IdentityError::TooLarge)?.to_le_bytes());
        for (tag, value) in &exif {
            write_ascii_entry(&mut output, **tag, value, &mut payload_offset, &mut payloads)?;
        }
        output.extend_from_slice(&0u32.to_le_bytes()); // next EXIF IFD
    }

    for payload in payloads {
        output.extend_from_slice(&payload);
    }
    Ok(output)
}

fn jpeg_insert(input: &[u8], exif: &[u8]) -> Result<Vec<u8>, IdentityError> {
    if input.len() < 4 || &input[..2] != b"\xFF\xD8" {
        return Err(IdentityError::Invalid);
    }
    let payload_len = 6usize.checked_add(exif.len()).ok_or(IdentityError::TooLarge)?;
    let segment_len = payload_len.checked_add(2).ok_or(IdentityError::TooLarge)?;
    let segment_len = u16::try_from(segment_len).map_err(|_| IdentityError::TooLarge)?;
    let mut output = Vec::with_capacity(input.len() + payload_len + 4);
    output.extend_from_slice(&input[..2]);
    output.extend_from_slice(&[0xFF, 0xE1]);
    output.extend_from_slice(&segment_len.to_be_bytes());
    output.extend_from_slice(b"Exif\0\0");
    output.extend_from_slice(exif);
    output.extend_from_slice(&input[2..]);
    Ok(output)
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

fn png_insert(input: &[u8], exif: &[u8]) -> Result<Vec<u8>, IdentityError> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1A\n";
    if input.len() < 20 || !input.starts_with(SIGNATURE) {
        return Err(IdentityError::Invalid);
    }
    let length = u32::try_from(exif.len()).map_err(|_| IdentityError::TooLarge)?;
    let mut body = Vec::with_capacity(4 + exif.len());
    body.extend_from_slice(b"eXIf");
    body.extend_from_slice(exif);

    let mut chunk = Vec::with_capacity(12 + exif.len());
    chunk.extend_from_slice(&length.to_be_bytes());
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&crc32(&body).to_be_bytes());

    let ihdr_len = u32::from_be_bytes(input[8..12].try_into().map_err(|_| IdentityError::Invalid)?) as usize;
    if &input[12..16] != b"IHDR" || ihdr_len != 13 || input.len() < 33 {
        return Err(IdentityError::Invalid);
    }
    let insert_at = 8 + 12 + ihdr_len;
    let mut output = Vec::with_capacity(input.len() + chunk.len());
    output.extend_from_slice(&input[..insert_at]);
    output.extend_from_slice(&chunk);
    output.extend_from_slice(&input[insert_at..]);
    Ok(output)
}

type WebpChunk = ([u8; 4], Vec<u8>);

fn read_webp_chunks(input: &[u8]) -> Result<Vec<WebpChunk>, IdentityError> {
    if input.len() < 12 || &input[..4] != b"RIFF" || &input[8..12] != b"WEBP" {
        return Err(IdentityError::Invalid);
    }
    let declared = u32::from_le_bytes(input[4..8].try_into().map_err(|_| IdentityError::Invalid)?) as usize;
    if declared.checked_add(8) != Some(input.len()) {
        return Err(IdentityError::Invalid);
    }
    let mut chunks = Vec::new();
    let mut position = 12usize;
    while position < input.len() {
        if input.len() - position < 8 { return Err(IdentityError::Invalid); }
        let kind: [u8; 4] = input[position..position + 4].try_into().map_err(|_| IdentityError::Invalid)?;
        let size = u32::from_le_bytes(input[position + 4..position + 8].try_into().map_err(|_| IdentityError::Invalid)?) as usize;
        let start = position + 8;
        let end = start.checked_add(size).ok_or(IdentityError::TooLarge)?;
        let padded = end.checked_add(size & 1).ok_or(IdentityError::TooLarge)?;
        if padded > input.len() { return Err(IdentityError::Invalid); }
        chunks.push((kind, input[start..end].to_vec()));
        position = padded;
    }
    Ok(chunks)
}

fn write_webp_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Result<(), IdentityError> {
    let size = u32::try_from(data.len()).map_err(|_| IdentityError::TooLarge)?;
    output.extend_from_slice(kind);
    output.extend_from_slice(&size.to_le_bytes());
    output.extend_from_slice(data);
    if data.len() & 1 != 0 { output.push(0); }
    Ok(())
}

fn webp_dimensions(chunks: &[([u8; 4], Vec<u8>)]) -> Result<(u32, u32), IdentityError> {
    for (kind, data) in chunks {
        if kind == b"VP8X" && data.len() >= 10 {
            let width = 1 + u32::from_le_bytes([data[4], data[5], data[6], 0]);
            let height = 1 + u32::from_le_bytes([data[7], data[8], data[9], 0]);
            return Ok((width, height));
        }
        if kind == b"VP8 " && data.len() >= 10 && data[3..6] == [0x9D, 0x01, 0x2A] {
            let width = u16::from_le_bytes([data[6], data[7]]) & 0x3FFF;
            let height = u16::from_le_bytes([data[8], data[9]]) & 0x3FFF;
            return Ok((width as u32, height as u32));
        }
        if kind == b"VP8L" && data.len() >= 5 && data[0] == 0x2F {
            let width = 1 + (data[1] as u32 | ((data[2] as u32 & 0x3F) << 8));
            let height = 1 + ((data[2] as u32 >> 6) | ((data[3] as u32) << 2) | ((data[4] as u32 & 0x0F) << 10));
            return Ok((width, height));
        }
    }
    Err(IdentityError::UnsupportedContainer)
}

fn webp_insert(input: &[u8], exif: &[u8]) -> Result<Vec<u8>, IdentityError> {
    let mut chunks = read_webp_chunks(input)?;
    if chunks.iter().any(|(kind, _)| kind == b"EXIF") {
        chunks.retain(|(kind, _)| kind != b"EXIF");
    }
    let (width, height) = webp_dimensions(&chunks)?;
    if width == 0 || height == 0 || width > 16_777_216 || height > 16_777_216 {
        return Err(IdentityError::Invalid);
    }

    let mut flags = 0x08u8; // EXIF metadata is present.
    if let Some((_, vp8x)) = chunks.iter_mut().find(|(kind, _)| kind == b"VP8X") {
        if vp8x.len() < 10 { return Err(IdentityError::Invalid); }
        vp8x[0] |= flags;
    } else {
        if chunks.iter().any(|(kind, _)| kind == b"ANIM") { flags |= 0x02; }
        if chunks.iter().any(|(kind, _)| kind == b"ICCP") { flags |= 0x20; }
        if chunks.iter().any(|(kind, _)| kind == b"ALPH")
            || chunks.iter().any(|(kind, data)| kind == b"VP8L" && data.get(4).is_some_and(|flags| *flags & 0x10 != 0))
        {
            flags |= 0x10;
        }
        let mut vp8x = vec![0u8; 10];
        vp8x[0] = flags;
        let width_m1 = width - 1;
        let height_m1 = height - 1;
        vp8x[4] = width_m1 as u8;
        vp8x[5] = (width_m1 >> 8) as u8;
        vp8x[6] = (width_m1 >> 16) as u8;
        vp8x[7] = height_m1 as u8;
        vp8x[8] = (height_m1 >> 8) as u8;
        vp8x[9] = (height_m1 >> 16) as u8;
        chunks.insert(0, (*b"VP8X", vp8x));
    }
    chunks.retain(|(kind, _)| kind != b"EXIF");
    chunks.push((*b"EXIF", [b"Exif\0\0".as_slice(), exif].concat()));

    let mut output = b"RIFF\0\0\0\0WEBP".to_vec();
    for (kind, data) in &chunks {
        write_webp_chunk(&mut output, kind, data)?;
    }
    let riff_length = u32::try_from(output.len().checked_sub(8).ok_or(IdentityError::Invalid)?)
        .map_err(|_| IdentityError::TooLarge)?;
    output[4..8].copy_from_slice(&riff_length.to_le_bytes());
    Ok(output)
}

/// Apply a profile to a supported still image. Recognized old identity and
/// descriptive metadata is removed first; selected fields are reinserted.
/// Non-identity sensitive fields (including GPS, comments and XMP) are removed
/// by the format-specific cleaner. Content Credentials are preserved unless
/// a separate explicit opt-in is passed.
pub fn rewrite_image(
    input: &[u8],
    profile: &IdentityProfile,
    remove_content_credentials: bool,
    source_sha256: &str,
) -> Result<Vec<u8>, IdentityError> {
    let original = crate::metadata::inspect(input)
        .map_err(|_| IdentityError::Invalid)?;
    let values = select_values(&original, profile, source_sha256);
    let cleaned = match containers::clean_metadata(input, remove_content_credentials) {
        Ok((bytes, _)) => bytes,
        Err(ContainerError::NothingToClean) => input.to_vec(),
        Err(error) => return Err(IdentityError::Container(error)),
    };
    let output = if values.is_empty() {
        cleaned
    } else {
        let tiff = encode_tiff(&values)?;
        if input.starts_with(&[0xFF, 0xD8]) {
            jpeg_insert(&cleaned, &tiff)?
        } else if input.starts_with(b"\x89PNG\r\n\x1A\n") {
            png_insert(&cleaned, &tiff)?
        } else if input.starts_with(b"RIFF") && input.get(8..12) == Some(&b"WEBP"[..]) {
            webp_insert(&cleaned, &tiff)?
        } else {
            return Err(IdentityError::UnsupportedContainer);
        }
    };

    // Re-open the result with the same metadata reader used by the inspection UI.
    // The output must contain exactly the selected identity fields and values.
    let verified = crate::metadata::inspect(&output).map_err(|_| IdentityError::Invalid)?;
    for field in all_fields() {
        let expected = values.get(&field.exif_tag());
        let found = verified.findings.iter().find(|finding| finding.key.eq_ignore_ascii_case(field.key()));
        match (expected, found) {
            (Some(expected), Some(found)) => {
                let expected = String::from_utf8_lossy(&expected[..expected.len().saturating_sub(1)]);
                if found.value.trim() != expected.trim() {
                    return Err(IdentityError::Invalid);
                }
            }
            (Some(_), None) | (None, Some(_)) => return Err(IdentityError::Invalid),
            (None, None) => {}
        }
    }
    Ok(output)
}

#[derive(Debug, thiserror::Error)]
pub enum ProfileStoreError {
    #[error("profile storage error: {0}")]
    Io(#[from] std::io::Error),
    #[error("profile data is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("profile name must contain at least one letter or number")]
    InvalidName,
    #[error("a profile with this name already exists")]
    AlreadyExists,
}

pub fn profile_store_directory() -> Result<PathBuf, ProfileStoreError> {
    if let Some(directory) = PROFILE_STORE_DIRECTORY.get() {
        std::fs::create_dir_all(directory)?;
        return Ok(directory.clone());
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    };
    let base = base.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "user configuration directory is unavailable"))?;
    let directory = base.join("MetaClean").join("profiles");
    std::fs::create_dir_all(&directory)?;
    Ok(directory)
}

pub fn installation_salt() -> String {
    use std::io::Write;
    let Ok(profiles) = profile_store_directory() else {
        return format!("fallback-{}", std::process::id());
    };
    let Some(directory) = profiles.parent() else {
        return format!("fallback-{}", std::process::id());
    };
    let path = directory.join("identity.salt");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim();
        if !existing.is_empty() {
            return existing.to_string();
        }
    }
    let salt = uuid::Uuid::new_v4().to_string();
    if let Ok(mut file) = std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        let _ = file.write_all(salt.as_bytes());
        let _ = file.sync_all();
    }
    std::fs::read_to_string(&path).map(|value| value.trim().to_string()).unwrap_or(salt)
}

fn profile_slug(name: &str) -> Result<String, ProfileStoreError> {
    let slug = name.chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == ' ' || *character == '-' || *character == '_')
        .map(|character| if character == ' ' || character == '_' { '-' } else { character.to_ascii_lowercase() })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        return Err(ProfileStoreError::InvalidName);
    }
    Ok(slug.chars().take(60).collect())
}

pub fn save_profile(profile: &IdentityProfile) -> Result<std::path::PathBuf, ProfileStoreError> {
    use std::io::Write;

    let directory = profile_store_directory()?;
    let slug = profile_slug(&profile.name)?;
    let destination = directory.join(format!("{slug}.json"));
    let payload = serde_json::to_vec_pretty(profile)?;

    // Create the final file exclusively. This is atomic with respect to name
    // collisions and avoids hard-link publication, which can be denied by
    // Android app sandboxes/filesystems even when ordinary private-file writes
    // are allowed.
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(ProfileStoreError::AlreadyExists);
        }
        Err(error) => return Err(ProfileStoreError::Io(error)),
    };

    let result = (|| -> Result<(), ProfileStoreError> {
        file.write_all(&payload)?;
        file.sync_all()?;
        drop(file);
        if let Ok(parent) = std::fs::File::open(&directory) {
            let _ = parent.sync_all();
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&destination);
    }
    result?;
    Ok(destination)
}

pub fn load_profile(name: &str) -> Result<IdentityProfile, ProfileStoreError> {
    let path = profile_store_directory()?.join(format!("{}.json", profile_slug(name)?));
    let file_type = std::fs::symlink_metadata(&path)?;
    if !file_type.file_type().is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "profile is not a regular file").into());
    }
    let contents = std::fs::read(path)?;
    Ok(serde_json::from_slice(&contents)?)
}

pub fn list_saved_profiles() -> Result<Vec<String>, ProfileStoreError> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(profile_store_directory()?)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().is_some_and(|extension| extension == "json")
            && let Some(name) = path.file_stem().and_then(|value| value.to_str())
        {
            names.push(name.replace('-', " "));
        }
    }
    names.sort_by_key(|name| name.to_ascii_lowercase());
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_offer_replace_remove_and_stable_pseudonyms() {
        let profile = IdentityProfile::custom_camera(
            "Example Camera Co.",
            "Studio 9000",
            "MetaClean Privacy Export",
            "",
            "",
        );
        assert!(matches!(profile.fields.get(&IdentityField::Make), Some(FieldPolicy::Replace(value)) if value == "Example Camera Co."));
        let alias = pseudonym(IdentityField::Model, "same-salt", "ab12");
        assert_eq!(alias, pseudonym(IdentityField::Model, "same-salt", "ab12"));
        assert_ne!(alias, pseudonym(IdentityField::Model, "different-salt", "ab12"));
    }

    #[test]
    fn writes_camera_and_lens_fields_in_the_linked_exif_ifd() {
        let mut values = BTreeMap::new();
        values.insert(IdentityField::Make.exif_tag(), ascii_value("Example Camera"));
        values.insert(IdentityField::Model.exif_tag(), ascii_value("Studio 9000"));
        values.insert(IdentityField::LensMake.exif_tag(), ascii_value("Example Optics"));
        values.insert(IdentityField::LensModel.exif_tag(), ascii_value("Prime 35mm"));
        values.insert(IdentityField::LensSerialNumber.exif_tag(), ascii_value("MC-LENS-1234"));
        let tiff = encode_tiff(&values).unwrap();

        // Wrap the TIFF in a JPEG EXIF APP1 segment and let the real metadata
        // parser follow IFD0's ExifIFDPointer into the second directory.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let payload_len = 6 + tiff.len();
        let segment_length = u16::try_from(payload_len + 2).unwrap();
        jpeg.extend_from_slice(&segment_length.to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02]);

        let report = crate::metadata::inspect(&jpeg).unwrap();
        let values: BTreeMap<&str, &str> = report.findings.iter()
            .map(|finding| (finding.key.as_str(), finding.value.trim_matches(char::from(0))))
            .collect();
        assert_eq!(values.get("Make"), Some(&"Example Camera"));
        assert_eq!(values.get("Model"), Some(&"Studio 9000"));
        assert_eq!(values.get("LensMake"), Some(&"Example Optics"));
        assert_eq!(values.get("LensModel"), Some(&"Prime 35mm"));
        assert_eq!(values.get("LensSerialNumber"), Some(&"MC-LENS-1234"));
    }

    #[test]
    fn encodes_exif_identity_tags_with_valid_offsets() {
        let mut values = BTreeMap::new();
        values.insert(IdentityField::Make.exif_tag(), ascii_value("Example Camera"));
        values.insert(IdentityField::Model.exif_tag(), ascii_value("Studio 9000"));
        let bytes = encode_tiff(&values).unwrap();
        assert_eq!(&bytes[..2], b"II");
        assert_eq!(u16::from_le_bytes([bytes[8], bytes[9]]), 2);
        assert!(bytes.windows(14).any(|window| window == b"Example Camera"));
        assert!(bytes.windows(11).any(|window| window == b"Studio 9000"));
    }
}
