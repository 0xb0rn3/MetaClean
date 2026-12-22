//! Shared, conservative media-library classification for every native target.
//! Discovery is deliberately broader than rewrite support: identifying a file
//! never implies that MetaClean can safely rewrite its container.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind { Image, Video, Audio, Document, Other }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryEntry {
    pub path: PathBuf,
    pub name: String,
    pub extension: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_epoch_seconds: i64,
}

const IMAGE: &[&str] = &[
    "jpg","jpeg","jpe","png","gif","webp","heic","heif","avif","bmp","tif","tiff",
    "dng","cr2","cr3","nef","arw","raf","rw2","orf","pef","srw","3fr","iiq","kdc","mos",
];
const VIDEO: &[&str] = &[
    "mp4","m4v","mkv","mov","3gp","3g2","webm","avi","wmv","mpg","mpeg","ts","m2ts",
    "mts","vob","ogv","mxf","m2v","asf","divx",
];
const AUDIO: &[&str] = &[
    "mp3","m4a","aac","wav","flac","ogg","opus","amr","aiff","aif","wma","mid","midi",
    "alac","ape","ac3","dts","mka","oga",
];
const DOCUMENT: &[&str] = &[
    "pdf","doc","docx","docm","odt","rtf","txt","md","csv","tsv","xls","xlsx","xlsm",
    "ods","ppt","pptx","pptm","odp","epub","pages","numbers","key","html","htm","xml",
];

pub fn classify_extension(extension: &str) -> FileKind {
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    if IMAGE.contains(&extension.as_str()) { FileKind::Image }
    else if VIDEO.contains(&extension.as_str()) { FileKind::Video }
    else if AUDIO.contains(&extension.as_str()) { FileKind::Audio }
    else if DOCUMENT.contains(&extension.as_str()) { FileKind::Document }
    else { FileKind::Other }
}

pub fn classify_path(path: &Path) -> FileKind {
    path.extension().and_then(|value| value.to_str())
        .map(classify_extension).unwrap_or(FileKind::Other)
}

pub fn is_noise_path(path: &Path) -> bool {
    const NOISE_DIRS: &[&str] = &[
        ".thumbnails", ".cache", "cache", "caches", "tmp", "temp", "thumbnails",
        "lost+found", "$recycle.bin", "recycle.bin",
    ];
    const NOISE_FILES: &[&str] = &[".nomedia", ".ds_store", "thumbs.db", "desktop.ini"];
    const NOISE_SUFFIXES: &[&str] = &[
        ".tmp",".temp",".part",".partial",".crdownload",".download",".lock",".swp",".log",".bak",
    ];
    let parts: Vec<String> = path.components()
        .map(|component| component.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    if parts.iter().any(|part| NOISE_DIRS.contains(&part.as_str()))
        || parts.iter().any(|part| part == ".trash" || part.starts_with(".trash-"))
        || parts.windows(3).any(|parts| parts[0] == ".local" && parts[1] == "share" && parts[2] == "trash")
        || parts.windows(2).any(|pair| pair[0] == "android" && (pair[1] == "data" || pair[1] == "obb"))
    {
        return true;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    NOISE_FILES.contains(&name.as_str()) || NOISE_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

pub fn inspect_entry(path: &Path) -> std::io::Result<Option<LibraryEntry>> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() || is_noise_path(path) { return Ok(None); }
    let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("").to_ascii_lowercase();
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let modified_epoch_seconds = metadata.modified().ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64);
    Ok(Some(LibraryEntry {
        path: path.to_path_buf(), name, extension: extension.clone(),
        kind: classify_extension(&extension), size_bytes: metadata.len(), modified_epoch_seconds,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_legacy_supported_discovery_types() {
        for ext in ["jpg","heic","avif","cr3","nef","gif","tiff"] { assert_eq!(classify_extension(ext), FileKind::Image, "{ext}"); }
        for ext in ["mp4","mkv","mov","webm","m2ts"] { assert_eq!(classify_extension(ext), FileKind::Video, "{ext}"); }
        for ext in ["mp3","flac","m4a","opus","wav"] { assert_eq!(classify_extension(ext), FileKind::Audio, "{ext}"); }
        for ext in ["pdf","docx","xlsx","pptx","odt","epub"] { assert_eq!(classify_extension(ext), FileKind::Document, "{ext}"); }
    }
    #[test]
    fn unsupported_files_are_classified_not_mislabeled_as_cleanable() {
        assert_eq!(classify_extension("exe"), FileKind::Other);
        assert_eq!(classify_extension("unknown"), FileKind::Other);
    }
    #[test]
    fn temporary_noise_is_excluded() {
        assert!(is_noise_path(Path::new("/library/.thumbnails/a.jpg")));
        assert!(is_noise_path(Path::new("/library/photo.jpg.crdownload")));
        assert!(!is_noise_path(Path::new("/library/photo.jpg")));
        assert!(!is_noise_path(Path::new("/library/MetaClean Duplicate Review/extra.jpg")));
        assert!(!is_noise_path(Path::new("/library/.metaclean-duplicate-review/extra.jpg")));
        assert!(is_noise_path(Path::new("/home/test/.local/share/Trash/files/photo.jpg")));
        assert!(is_noise_path(Path::new("/media/card/.Trash-1000/files/photo.jpg")));
    }
}
