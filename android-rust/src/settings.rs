//! Versioned, local-only settings shared by native app editions.
//! No account, telemetry or remote configuration is involved.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const SCHEMA_VERSION: u32 = 1;
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppSettings {
    pub schema_version: u32,
    pub library_root: Option<String>,
    pub monitor_enabled: bool,
    pub monitor_interval_seconds: u64,
    pub visual_duplicate_threshold: u32,
    pub include_hidden: bool,
    pub remove_content_credentials: bool,
    pub notifications_enabled: bool,
    pub show_unsupported_files: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            library_root: None,
            monitor_enabled: false,
            monitor_interval_seconds: 5,
            visual_duplicate_threshold: 8,
            include_hidden: true,
            remove_content_credentials: false,
            notifications_enabled: true,
            show_unsupported_files: true,
        }
    }
}

impl AppSettings {
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(SettingsError::Io(error)),
        };
        let size = file.metadata()?.len();
        if size > MAX_SETTINGS_BYTES { return Err(SettingsError::TooLarge); }
        let mut bytes = Vec::with_capacity(size as usize);
        file.read_to_end(&mut bytes)?;
        let mut settings: Self = serde_json::from_slice(&bytes).map_err(SettingsError::Json)?;
        if settings.schema_version != SCHEMA_VERSION {
            // Unknown/newer settings schemas are never rewritten destructively.
            return Err(SettingsError::UnsupportedSchema(settings.schema_version));
        }
        settings.normalize();
        Ok(settings)
    }

    pub fn load_or_default(path: &Path) -> Self {
        Self::load(path).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        let mut settings = self.clone();
        settings.normalize();
        let bytes = serde_json::to_vec_pretty(&settings).map_err(SettingsError::Json)?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES { return Err(SettingsError::TooLarge); }
        let parent = path.parent().ok_or(SettingsError::InvalidPath)?;
        std::fs::create_dir_all(parent)?;
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".metaclean-settings-{}-{sequence}.tmp", std::process::id()));
        let result = (|| {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            #[cfg(windows)]
            if path.exists() { std::fs::remove_file(path)?; }
            std::fs::rename(&temp, path)?;
            if let Ok(directory) = std::fs::File::open(parent) { let _ = directory.sync_all(); }
            Ok::<(), std::io::Error>(())
        })();
        if result.is_err() { let _ = std::fs::remove_file(&temp); }
        result.map_err(SettingsError::Io)
    }

    fn normalize(&mut self) {
        self.schema_version = SCHEMA_VERSION;
        self.monitor_interval_seconds = self.monitor_interval_seconds.clamp(2, 3600);
        self.visual_duplicate_threshold = self.visual_duplicate_threshold.clamp(1, 16);
        self.library_root = self.library_root.take().and_then(|root| {
            let cleaned = root.trim();
            if cleaned.is_empty() { None } else { Some(cleaned.to_string()) }
        });
    }
}

pub fn desktop_settings_path() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("APPDATA") {
            return PathBuf::from(base).join("MetaClean").join("settings.json");
        }
    }
    if let Some(base) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(base).join("metaclean").join("settings.json");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".config").join("metaclean").join("settings.json")
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("settings file is too large")]
    TooLarge,
    #[error("settings path is invalid")]
    InvalidPath,
    #[error("settings schema version {0} is not supported; existing file was left unchanged")]
    UnsupportedSchema(u32),
    #[error("settings file could not be read or written: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("metaclean-settings-{}-{label}.json", std::process::id()))
    }

    #[test]
    fn defaults_keep_destructive_privacy_options_off() {
        let settings = AppSettings::default();
        assert!(!settings.monitor_enabled);
        assert!(!settings.remove_content_credentials);
        assert!(settings.notifications_enabled);
    }

    #[test]
    fn round_trips_settings_and_normalizes_limits() {
        let path = temp_path("roundtrip");
        let mut settings = AppSettings::default();
        settings.library_root = Some("/media/photos".into());
        settings.monitor_enabled = true;
        settings.monitor_interval_seconds = 1;
        settings.visual_duplicate_threshold = 90;
        settings.save(&path).unwrap();
        let loaded = AppSettings::load(&path).unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(loaded.library_root.as_deref(), Some("/media/photos"));
        assert!(loaded.monitor_enabled);
        assert_eq!(loaded.monitor_interval_seconds, 2);
        assert_eq!(loaded.visual_duplicate_threshold, 16);
    }

    #[test]
    fn malformed_settings_are_not_silently_rewritten() {
        let path = temp_path("malformed");
        std::fs::write(&path, b"{not-json").unwrap();
        assert!(AppSettings::load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{not-json");
        let _ = std::fs::remove_file(path);
    }
}
