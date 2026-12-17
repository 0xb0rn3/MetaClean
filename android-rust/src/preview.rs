//! Bounded native image previews shared by Android and desktop.
//! Thumbnails are decoded in Rust and handed to Slint as an in-memory pixel buffer.

use std::io::{BufReader, Seek, SeekFrom};

use image::ImageReader;

const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 48_000_000;
const MAX_DIMENSION: u32 = 16_000;
const MAX_THUMBNAIL_EDGE: u32 = 320;

#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum ThumbnailError {
    #[error("image file exceeds the thumbnail safety limits")]
    TooLarge,
    #[error("image format is not supported for preview")]
    Unsupported,
    #[error("could not read image: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not decode image: {0}")]
    Decode(#[from] image::ImageError),
}

/// Decode a bounded still-image preview without modifying or exporting the source.
pub fn from_file(mut file: std::fs::File) -> Result<Thumbnail, ThumbnailError> {
    let size = file.metadata()?.len();
    if size == 0 || size > MAX_SOURCE_BYTES { return Err(ThumbnailError::TooLarge); }

    let dimension_reader = ImageReader::new(BufReader::new(file.try_clone()?)).with_guessed_format()?;
    let (width, height) = dimension_reader.into_dimensions()?;
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION || pixels > MAX_IMAGE_PIXELS {
        return Err(ThumbnailError::TooLarge);
    }

    // try_clone shares the underlying file offset on Unix. Rewind before the
    // actual decoder opens its independent buffered reader.
    file.seek(SeekFrom::Start(0))?;
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let decoded = reader.decode().map_err(|error| match error {
        image::ImageError::Unsupported(_) => ThumbnailError::Unsupported,
        other => ThumbnailError::Decode(other),
    })?;
    let rgba = decoded.thumbnail(MAX_THUMBNAIL_EDGE, MAX_THUMBNAIL_EDGE).to_rgba8();
    Ok(Thumbnail { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn decodes_a_bounded_rgba_thumbnail_from_png() {
        let image = image::RgbaImage::from_fn(640, 320, |x, y| image::Rgba([(x % 255) as u8, (y % 255) as u8, 90, 255]));
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image).write_to(&mut encoded, image::ImageFormat::Png).unwrap();
        let file_path = std::env::temp_dir().join(format!("metaclean-preview-{}.png", std::process::id()));
        std::fs::write(&file_path, encoded.into_inner()).unwrap();
        let result = from_file(std::fs::File::open(&file_path).unwrap()).unwrap();
        let _ = std::fs::remove_file(file_path);
        assert_eq!((result.width, result.height), (320, 160));
        assert_eq!(result.rgba.len(), 320 * 160 * 4);
    }

    #[test]
    fn rejects_unsupported_input_without_a_preview() {
        let file_path = std::env::temp_dir().join(format!("metaclean-preview-unsupported-{}.bin", std::process::id()));
        std::fs::write(&file_path, b"not an image").unwrap();
        let result = from_file(std::fs::File::open(&file_path).unwrap());
        let _ = std::fs::remove_file(file_path);
        assert!(result.is_err());
    }
}
