pub mod ai_metadata;
#[cfg(target_os = "android")]
pub mod android_bridge;
pub mod clean;
pub mod containers;
pub mod duplicates;
pub mod hash;
pub mod media;
pub mod metadata;
pub mod receipt;
pub mod processing;
pub mod identity;
#[cfg(feature = "desktop")]
pub mod desktop;
#[cfg(feature = "desktop")]
pub mod lan;

#[cfg(target_os = "android")]
use std::sync::{Arc, Mutex};

// Enables Slint standard-widget SVG/PNG/JPEG decoders for embedded resources.
#[cfg(target_os = "android")]
#[allow(dead_code)]
type SlintEmbeddedImageDecoder = i_slint_core::graphics::Image;

#[cfg(target_os = "android")]
use crate::media::{MediaItem, MediaKind, MediaState};

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let bridge_app = app.clone();
    if let Err(error) = slint::android::init(app) {
        log_android_startup_error(&format!("Slint Android initialization failed: {error}"));
        return;
    }

    let window = match MainWindow::new() {
        Ok(window) => window,
        Err(error) => {
            log_android_startup_error(&format!("MetaClean window creation failed: {error}"));
            return;
        }
    };

    let items: Arc<Mutex<Vec<MediaItem>>> = Arc::new(Mutex::new(Vec::new()));
    let weak_window = window.as_weak();
    window.on_action({
        let items = Arc::clone(&items);
        move |action| match action.as_str() {
            "grant-media-access" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_status_message("Opening Android photo and video permissions…".into());
                    window.set_gallery_summary("Choose full or selected media access in the Android permission dialog.".into());
                }
                android_bridge::request_gallery_permissions(bridge_app.clone());
            }
            "scan" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_status_message("Scanning the media Android makes available…".into());
                    window.set_gallery_summary("Reading MediaStore metadata. Media files are not uploaded.".into());
                }

                let app_for_scan = bridge_app.clone();
                let items_for_scan = Arc::clone(&items);
                let weak_for_scan = weak_window.clone();
                std::thread::spawn(move || {
                    let result = android_bridge::gallery_access(&app_for_scan).and_then(|access| {
                        if !access.can_read_any() {
                            return Err("No gallery permission. Grant photo/video access or choose selected media first.".to_string());
                        }
                        android_bridge::scan_gallery(&app_for_scan).map(|items| (access, items))
                    });

                    match result {
                        Ok((access, scanned)) => {
                            if let Ok(mut saved) = items_for_scan.lock() {
                                *saved = scanned.clone();
                            }

                            let photos = scanned.iter().filter(|item| is_photo(item.kind)).count();
                            let videos = scanned.iter().filter(|item| item.kind == MediaKind::Video).count();
                            let total = scanned.len();
                            let summary = if access.is_full() {
                                format!("Indexed {total} accessible items. Showing the newest items first.")
                            } else {
                                format!("Limited gallery access: {total} selected or permitted items are visible to MetaClean.")
                            };
                            let rows = rows_for(&scanned, "Photos");
                            let status = format!("Scan complete · {photos} photos · {videos} videos");
                            let weak = weak_for_scan.clone();

                            if let Err(error) = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak.upgrade() {
                                    window.set_photo_count(photos.to_string().into());
                                    window.set_video_count(videos.to_string().into());
                                    window.set_gallery_summary(summary.into());
                                    window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                                    window.set_active_tab("Photos".into());
                                    window.set_selected_media_id("".into());
                                    window.set_selected_media_name("".into());
                                    window.set_can_delete_selected(false);
                                    window.set_status_message(status.into());
                                }
                            }) {
                                log_android_startup_error(&format!("Could not update gallery UI: {error}"));
                            }
                        }
                        Err(error) => {
                            let weak = weak_for_scan;
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak.upgrade() {
                                    window.set_status_message(error.clone().into());
                                    window.set_gallery_summary("No media has been changed. Check Android photo/video permissions and scan again.".into());
                                }
                            });
                        }
                    }
                });
            }
            "Photos" | "Videos" | "Gallery" => {
                let tab = if action == "Videos" { "Videos" } else { "Photos" };
                let scanned = items.lock().map(|items| items.clone()).unwrap_or_default();
                let rows = rows_for(&scanned, tab);
                if let Some(window) = weak_window.upgrade() {
                    window.set_active_tab(tab.into());
                    window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                    window.set_status_message(format!("Showing {} {}", rows.len(), tab.to_ascii_lowercase()).into());
                }
            }
            "select-media" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let selected_id = window.get_selected_media_id().to_string();
                let selected_name = window.get_selected_media_name().to_string();
                window.set_status_message(format!("Inspecting {selected_name}…").into());
                window.set_inspection_summary("Opening the selected MediaStore item and checking its embedded metadata…".into());
                window.set_can_delete_selected(false);

                let selected_item = items.lock().ok()
                    .and_then(|saved| saved.iter().find(|item| item.media_store_id == selected_id).cloned());

                let Some(selected_item) = selected_item else {
                    window.set_inspection_summary("This item is no longer in the current gallery index. Scan again.".into());
                    return;
                };

                let app_for_inspection = bridge_app.clone();
                let weak_for_inspection = weak_window.clone();
                std::thread::spawn(move || {
                    let result = android_bridge::open_media_file(&app_for_inspection, &selected_item.content_uri)
                        .map_err(|error| format!("Could not open selected media: {error}"))
                        .and_then(|file| {
                            let digest_file = file.try_clone()
                                .map_err(|error| format!("Could not create a read-only hash stream: {error}"))?;
                            let digest = hash::sha256_reader(digest_file)
                                .map_err(|error| format!("Could not hash selected media: {error}"))?;
                            let report = metadata::inspect_file(&file)
                                .map_err(|error| format!("Metadata inspection unavailable: {error}"))?;
                            Ok((report, hash::hex_digest(&digest.sha256), digest.bytes_read))
                        });

                    let weak = weak_for_inspection;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak.upgrade() {
                            match result {
                                Ok((report, sha256, bytes)) => {
                                    let summary = format_inspection_summary(&report, &sha256, bytes);
                                    let count = report.findings.len();
                                    let status = format!("Inspection complete · {count} metadata findings");
                                    window.set_inspection_summary(summary.into());
                                    window.set_status_message(status.into());
                                    window.set_can_delete_selected(false);
                                }
                                Err(error) => {
                                    window.set_inspection_summary(error.clone().into());
                                    window.set_status_message(error.into());
                                    window.set_can_delete_selected(false);
                                }
                            }
                        }
                    });
                });
            }
            "delete-confirmed" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_status_message("Deletion is locked until a cleaned output is verified and recorded.".into());
                    window.set_can_delete_selected(false);
                }
            }
            "Activity" | "LAN" | "Settings" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_status_message(format!("{action} tools are being built for the native release.".into()));
                }
            }
            _ => {}
        }
    });

    if let Err(error) = window.run() {
        log_android_startup_error(&format!("MetaClean UI stopped: {error}"));
    }
}

#[cfg(target_os = "android")]
fn is_photo(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Photo | MediaKind::AnimatedImage | MediaKind::RawPhoto)
}

#[cfg(target_os = "android")]
fn rows_for(items: &[MediaItem], tab: &str) -> Vec<MediaRow> {
    items.iter()
        .filter(|item| match tab {
            "Videos" => item.kind == MediaKind::Video,
            _ => is_photo(item.kind),
        })
        .take(100)
        .map(|item| {
            let kind = match item.kind {
                MediaKind::Photo => "Photo",
                MediaKind::Video => "Video",
                MediaKind::AnimatedImage => "Animated image",
                MediaKind::RawPhoto => "RAW photo",
                MediaKind::Unknown => "Unsupported",
            };
            let mime = item.mime_type.as_deref().unwrap_or("Unknown format");
            MediaRow {
                media_id: item.media_store_id.clone().into(),
                display_name: item.display_name.clone().into(),
                media_kind: kind.into(),
                detail: format!("{mime} · {} · {}", format_bytes(item.size_bytes), item.relative_path.as_deref().unwrap_or("Media")).into(),
                state: match item.state {
                    MediaState::New => "NEW",
                    MediaState::NeedsReview => "REVIEW",
                    MediaState::HasMetadata => "META",
                    MediaState::ReadyToClean => "READY",
                    MediaState::CleanedByMetaClean => "CLEAN",
                    MediaState::Unsupported => "UNSUPPORTED",
                    MediaState::PermissionLost => "NO ACCESS",
                    MediaState::Error => "ERROR",
                }.into(),
            }
        })
        .collect()
}

#[cfg(target_os = "android")]
fn format_inspection_summary(report: &metadata::MetadataReport, sha256: &str, bytes: u64) -> String {
    let mut lines = Vec::new();
    lines.push(format!("{} · {} bytes", report.format, bytes));
    lines.push(format!("SHA-256 {}", sha256));
    if report.findings.is_empty() {
        lines.push("No recognized metadata fields were found in the inspected structures. This does not prove the file contains no other metadata or pixel-level marks.".to_string());
        return lines.join("\n");
    }

    lines.push(format!("{} findings", report.findings.len()));
    for finding in report.findings.iter().take(8) {
        let value: String = finding.value.chars().take(160).collect();
        lines.push(format!("{} · {}: {}", finding.group, finding.key, value));
        for evidence in finding.ai_evidence.iter().take(3) {
            lines.push(format!("AI evidence · {} · {:?}", evidence.label, evidence.confidence));
        }
    }
    let ai_count = report.findings.iter().map(|finding| finding.ai_evidence.len()).sum::<usize>();
    if ai_count > 0 {
        lines.push(format!("{ai_count} AI-generation evidence markers found in embedded metadata."));
    }
    if report.findings.iter().any(|finding| finding.content_credentials) {
        lines.push("Content Credentials found. Removing provenance is a separate opt-in.".to_string());
    }
    lines.join("\n")
}

#[cfg(target_os = "android")]
fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if size < KB * KB {
        format!("{:.1} KB", size / KB)
    } else if size < KB * KB * KB {
        format!("{:.1} MB", size / (KB * KB))
    } else {
        format!("{:.2} GB", size / (KB * KB * KB))
    }
}

slint::include_modules!();

#[cfg(target_os = "android")]
fn log_android_startup_error(message: &str) {
    eprintln!("{message}");
}
