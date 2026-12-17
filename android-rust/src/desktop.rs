//! Native Linux and Windows adapter for the shared MetaClean Rust core.

use std::error::Error;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use rayon::ThreadPoolBuilder;
use walkdir::WalkDir;

use crate::duplicates::{exact_groups, HashedMedia};
use crate::hash::{hex_digest, sha256_reader};
use crate::lan::{start_host, HostHandle};
use crate::metadata::{self, MetadataReport};
use crate::processing::{clean_and_replace, clean_to_copy};
use crate::{MainWindow, MediaRow};

#[derive(Debug, Clone)]
struct DesktopItem {
    path: PathBuf,
    name: String,
    extension: String,
    size_bytes: u64,
    modified_epoch_seconds: i64,
    kind: DesktopKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesktopKind {
    Photo,
    Video,
}

impl DesktopItem {
    fn id(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    fn detail(&self) -> String {
        format!(
            "{} · {} · {}",
            self.extension.to_ascii_uppercase(),
            format_bytes(self.size_bytes),
            self.path.parent().unwrap_or(Path::new("")).display()
        )
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let size = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if size < KIB * KIB {
        format!("{:.1} KB", size / KIB)
    } else if size < KIB * KIB * KIB {
        format!("{:.1} MB", size / (KIB * KIB))
    } else {
        format!("{:.2} GB", size / (KIB * KIB * KIB))
    }
}

fn media_kind(extension: &str) -> Option<DesktopKind> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "webp" => Some(DesktopKind::Photo),
        "mp4" | "mov" | "m4v" | "3gp" | "3g2" => Some(DesktopKind::Video),
        _ => None,
    }
}

fn scan_library(root: &Path) -> Result<Vec<DesktopItem>, String> {
    if !root.is_dir() {
        return Err("Choose a folder that exists and can be read.".into());
    }

    let mut items = Vec::new();
    let mut inaccessible = 0usize;
    for entry in WalkDir::new(root)
        .follow_links(false)
        .max_open(64)
        .into_iter()
    {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                inaccessible = inaccessible.saturating_add(1);
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(extension) = entry.path().extension().and_then(|value| value.to_str()) else {
            continue;
        };
        let Some(kind) = media_kind(extension) else {
            continue;
        };
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => {
                inaccessible = inaccessible.saturating_add(1);
                continue;
            }
        };
        let modified_epoch_seconds = metadata.modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
            .unwrap_or_default();
        items.push(DesktopItem {
            path: entry.path().to_path_buf(),
            name: entry.file_name().to_string_lossy().into_owned(),
            extension: extension.to_ascii_lowercase(),
            size_bytes: metadata.len(),
            modified_epoch_seconds,
            kind,
        });
    }

    items.sort_by(|a, b| {
        b.modified_epoch_seconds.cmp(&a.modified_epoch_seconds)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    if inaccessible > 0 {
        eprintln!("MetaClean skipped {inaccessible} inaccessible paths while indexing.");
    }
    Ok(items)
}

fn rows_for(items: &[DesktopItem], tab: &str, query: &str) -> Vec<MediaRow> {
    let query = query.trim().to_ascii_lowercase();
    items.iter()
        .filter(|item| match tab {
            "Videos" => item.kind == DesktopKind::Video,
            "Photos" => item.kind == DesktopKind::Photo,
            _ => true,
        })
        .filter(|item| query.is_empty() || item.name.to_ascii_lowercase().contains(&query)
            || item.path.to_string_lossy().to_ascii_lowercase().contains(&query))
        .take(400)
        .map(|item| MediaRow {
            media_id: item.id().into(),
            display_name: item.name.clone().into(),
            media_kind: match item.kind {
                DesktopKind::Photo => "Photo",
                DesktopKind::Video => "Video",
            }.into(),
            detail: item.detail().into(),
            state: "INDEXED".into(),
        })
        .collect()
}

fn report_summary(report: &MetadataReport, sha256: &str, bytes: u64) -> String {
    let mut lines = vec![
        format!("{} · {}", report.format, format_bytes(bytes)),
        format!("SHA-256 {sha256}"),
    ];
    if report.findings.is_empty() {
        lines.push("No recognized metadata fields were found in the supported structures. This does not prove the file contains no other metadata or pixel-level marks.".into());
        return lines.join("\n");
    }
    lines.push(format!("{} metadata findings", report.findings.len()));
    for finding in report.findings.iter().take(40) {
        let value: String = finding.value.chars().take(240).collect();
        lines.push(format!("{} · {}: {}", finding.group, finding.key, value));
        for evidence in finding.ai_evidence.iter().take(3) {
            lines.push(format!("AI metadata evidence · {} · {:?}", evidence.label, evidence.confidence));
        }
        if finding.content_credentials {
            lines.push("Content Credentials are present. Removing provenance is a separate opt-in.".into());
        }
    }
    if report.findings.len() > 40 {
        lines.push(format!("… {} more findings not shown", report.findings.len() - 40));
    }
    lines.join("\n")
}

fn worker_count() -> usize {
    std::env::var("METACLEAN_WORKERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map(usize::from).unwrap_or(4))
        .clamp(1, 64)
}

fn duplicate_summary(items: &[DesktopItem]) -> Result<String, String> {
    let pool = ThreadPoolBuilder::new()
        .num_threads(worker_count())
        .build()
        .map_err(|error| error.to_string())?;
    let hashed: Vec<HashedMedia> = pool.install(|| {
        items.par_iter().filter_map(|item| {
            let file = File::open(&item.path).ok()?;
            let digest = sha256_reader(file).ok()?;
            Some(HashedMedia {
                media_store_id: item.id(),
                display_name: item.name.clone(),
                size_bytes: digest.bytes_read,
                sha256: hex_digest(&digest.sha256),
            })
        }).collect()
    });
    let groups = exact_groups(hashed);
    if groups.is_empty() {
        return Ok(format!(
            "Duplicate scan complete. {} supported files were hashed in parallel; no exact duplicate groups were found.",
            items.len()
        ));
    }
    let reclaimed = groups.iter().map(|group| group.reclaimable_bytes).sum::<u64>();
    let mut lines = vec![
        format!("{} exact duplicate groups · {} potential reclaimable", groups.len(), format_bytes(reclaimed)),
        "Files are compared by content hash and size; filenames are not used as proof.".into(),
    ];
    for (index, group) in groups.iter().take(30).enumerate() {
        lines.push(format!(
            "{}. {} copies · {} each · {} reclaimable",
            index + 1,
            group.media.len(),
            format_bytes(group.size_bytes),
            format_bytes(group.reclaimable_bytes)
        ));
        for member in group.media.iter().take(6) {
            lines.push(format!("   • {}", member.display_name));
        }
    }
    if groups.len() > 30 {
        lines.push(format!("… {} additional groups", groups.len() - 30));
    }
    lines.push("No files were deleted. Review each group before taking action.".into());
    Ok(lines.join("\n"))
}

fn selected_item(items: &Arc<Mutex<Vec<DesktopItem>>>, id: &str) -> Option<DesktopItem> {
    items.lock().ok()?.iter().find(|item| item.id() == id).cloned()
}

fn clean_copy_destination(source: &Path) -> PathBuf {
    let parent = source.parent().unwrap_or(Path::new("."));
    let folder = parent.join("MetaClean-cleaned");
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    let mut candidate = folder.join(name.as_ref());
    if candidate.exists() {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let extension = source.extension().and_then(|value| value.to_str()).unwrap_or("media");
        candidate = folder.join(format!("{stem}.metaclean-cleaned.{extension}"));
    }
    let mut number = 2u32;
    while candidate.exists() {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let extension = source.extension().and_then(|value| value.to_str()).unwrap_or("media");
        candidate = folder.join(format!("{stem}.metaclean-cleaned-{number}.{extension}"));
        number = number.saturating_add(1);
    }
    candidate
}

fn spawn_scan(
    root: PathBuf,
    items: Arc<Mutex<Vec<DesktopItem>>>,
    weak: slint::Weak<MainWindow>,
    tab: String,
    query: String,
) {
    std::thread::spawn(move || {
        let result = scan_library(&root);
        let weak_update = weak.clone();
        match result {
            Ok(scanned) => {
                let photos = scanned.iter().filter(|item| item.kind == DesktopKind::Photo).count();
                let videos = scanned.len().saturating_sub(photos);
                let rows = rows_for(&scanned, &tab, &query);
                let summary = format!(
                    "Indexed {} supported media files · {} photos · {} videos. Scanning is read-only.",
                    scanned.len(), photos, videos
                );
                let status = format!("Index complete · {} files · {} parallel workers available", scanned.len(), worker_count());
                let root_text = root.display().to_string();
                if let Ok(mut saved) = items.lock() {
                    *saved = scanned;
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak_update.upgrade() {
                        window.set_photo_count(photos.to_string().into());
                        window.set_video_count(videos.to_string().into());
                        window.set_gallery_summary(summary.into());
                        window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                        window.set_active_tab(tab.into());
                        window.set_root_path(root_text.clone().into());
                        window.set_status_message(status.into());
                        window.set_selected_media_id("".into());
                        window.set_selected_media_name("".into());
                        window.set_has_selection(false);
                        window.set_can_delete_selected(false);
                    }
                });
            }
            Err(error) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak_update.upgrade() {
                        window.set_status_message(error.into());
                        window.set_gallery_summary("No files were changed. Choose another folder or check its permissions.".into());
                    }
                });
            }
        }
    });
}

pub fn run() -> Result<(), Box<dyn Error>> {
    let window = MainWindow::new()?;
    window.set_is_desktop(true);
    window.set_source_action_label("Choose library folder".into());
    window.set_status_message("Choose a media folder to start a local index.".into());
    window.set_gallery_summary("Select a folder containing photos and videos. MetaClean reads files locally.".into());
    window.set_lan_summary("LAN hosting is off. Start it only when you want to receive files from a trusted private network.".into());

    let items: Arc<Mutex<Vec<DesktopItem>>> = Arc::new(Mutex::new(Vec::new()));
    let root: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let host: Arc<Mutex<Option<HostHandle>>> = Arc::new(Mutex::new(None));
    let weak = window.as_weak();

    window.on_action({
        let items = Arc::clone(&items);
        let root = Arc::clone(&root);
        let host = Arc::clone(&host);
        let weak_window = weak.clone();
        move |action| {
            let action = action.to_string();
            match action.as_str() {
                "grant-media-access" => {
                    if let Some(folder) = rfd::FileDialog::new().set_title("Choose MetaClean library folder").pick_folder() {
                        if let Ok(mut selected_root) = root.lock() {
                            *selected_root = Some(folder.clone());
                        }
                        if let Some(window) = weak_window.upgrade() {
                            window.set_status_message("Indexing the selected folder…".into());
                            window.set_root_path(folder.display().to_string().into());
                        }
                        spawn_scan(folder, Arc::clone(&items), weak_window.clone(), "Photos".into(), String::new());
                    }
                }
                "scan" => {
                    let selected_root = root.lock().ok().and_then(|value| value.clone());
                    if let Some(folder) = selected_root {
                        if let Some(window) = weak_window.upgrade() {
                            window.set_status_message("Scanning the library…".into());
                        }
                        let tab = weak_window.upgrade().map(|window| window.get_active_tab().to_string()).unwrap_or_else(|| "Photos".into());
                        let query = weak_window.upgrade().map(|window| window.get_search_query().to_string()).unwrap_or_default();
                        spawn_scan(folder, Arc::clone(&items), weak_window.clone(), tab, query);
                    } else if let Some(window) = weak_window.upgrade() {
                        window.set_status_message("Choose a library folder first.".into());
                        window.action("grant-media-access".into());
                    }
                }
                "Photos" | "Videos" | "Gallery" => {
                    let tab = if action == "Videos" { "Videos" } else { "Photos" };
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    let query = weak_window.upgrade().map(|window| window.get_search_query().to_string()).unwrap_or_default();
                    let rows = rows_for(&saved, tab, &query);
                    if let Some(window) = weak_window.upgrade() {
                        window.set_active_tab(tab.into());
                        window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                        window.set_status_message(format!("Showing {} {} · {} files indexed", rows.len(), tab.to_ascii_lowercase(), saved.len()).into());
                    }
                }
                "select-media" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let id = window.get_selected_media_id().to_string();
                    let Some(item) = selected_item(&items, &id) else {
                        window.set_inspection_summary("This item is no longer in the index. Scan the library again.".into());
                        return;
                    };
                    window.set_has_selection(true);
                    window.set_can_delete_selected(false);
                    window.set_status_message(format!("Inspecting {}…", item.name).into());
                    window.set_inspection_summary("Reading the selected file and calculating its SHA-256 digest…".into());
                    let weak_inspect = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = (|| -> Result<(MetadataReport, String, u64), String> {
                            let file = File::open(&item.path).map_err(|error| error.to_string())?;
                            let hash_file = file.try_clone().map_err(|error| error.to_string())?;
                            let digest = sha256_reader(hash_file).map_err(|error| error.to_string())?;
                            let report = metadata::inspect_file(&file).map_err(|error| error.to_string())?;
                            Ok((report, hex_digest(&digest.sha256), digest.bytes_read))
                        })();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_inspect.upgrade() {
                                match result {
                                    Ok((report, hash, bytes)) => {
                                        let count = report.findings.len();
                                        window.set_inspection_summary(report_summary(&report, &hash, bytes).into());
                                        window.set_status_message(format!("Inspection complete · {count} metadata findings").into());
                                    }
                                    Err(error) => {
                                        window.set_inspection_summary(error.clone().into());
                                        window.set_status_message(error.into());
                                    }
                                }
                            }
                        });
                    });
                }
                "clean-copy" => {
                    let id = weak_window.upgrade().map(|window| window.get_selected_media_id().to_string()).unwrap_or_default();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message("Preparing a verified cleaned copy…".into());
                    }
                    let weak_clean = weak_window.clone();
                    std::thread::spawn(move || {
                        let destination = clean_copy_destination(&item.path);
                        let result = clean_to_copy(&item.path, &destination, false);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_clean.upgrade() {
                                match result {
                                    Ok(summary) => window.set_status_message(format!(
                                        "Verified {} · {} bytes · {} metadata segments removed{}",
                                        summary.output_path.display(), summary.output_bytes, summary.removed_segments,
                                        if summary.changed { "" } else { " · source already had no supported removable metadata" }
                                    ).into()),
                                    Err(error) => window.set_status_message(format!("Clean copy failed: {error}").into()),
                                }
                            }
                        });
                    });
                }
                "replace-confirmed" => {
                    let id = weak_window.upgrade().map(|window| window.get_selected_media_id().to_string()).unwrap_or_default();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message("Rechecking source, staging output and making a recovery backup…".into());
                    }
                    let weak_replace = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = clean_and_replace(&item.path, false);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_replace.upgrade() {
                                match result {
                                    Ok(summary) => window.set_status_message(format!(
                                        "Verified replacement complete · backup: {}",
                                        summary.backup_path.map(|path| path.display().to_string()).unwrap_or_else(|| "not required; source already clean".into())
                                    ).into()),
                                    Err(error) => window.set_status_message(format!("Original was not replaced: {error}").into()),
                                }
                            }
                        });
                    });
                }
                "duplicates" | "Activity" => {
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message("Hashing the library in parallel… originals remain untouched.".into());
                    }
                    let weak_dupes = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = duplicate_summary(&saved);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_dupes.upgrade() {
                                match result {
                                    Ok(summary) => {
                                        window.set_inspection_summary(summary.clone().into());
                                        window.set_status_message("Exact duplicate scan complete · no files were removed.".into());
                                    }
                                    Err(error) => window.set_status_message(format!("Duplicate scan failed: {error}").into()),
                                }
                            }
                        });
                    });
                }
                "LAN" => {
                    let existing = host.lock().ok().and_then(|mut host| host.take());
                    if let Some(existing) = existing {
                        existing.stop();
                        if let Some(window) = weak_window.upgrade() {
                            window.set_lan_summary("LAN hosting stopped. Its temporary access link has been revoked.".into());
                            window.set_status_message("Private LAN host stopped.".into());
                        }
                    } else {
                        match start_host() {
                            Ok(started) => {
                                let urls = started.urls().join("\n");
                                if let Ok(mut host_slot) = host.lock() {
                                    *host_slot = Some(started);
                                }
                                if let Some(window) = weak_window.upgrade() {
                                    window.set_lan_summary(format!("Private host is running. Share only with trusted devices on this network.\n{}", urls).into());
                                    window.set_status_message("Private LAN host started · token-protected · temporary uploads.".into());
                                }
                            }
                            Err(error) => if let Some(window) = weak_window.upgrade() {
                                window.set_lan_summary(format!("Could not start LAN hosting: {error}").into());
                                window.set_status_message("LAN host did not start.".into());
                            },
                        }
                    }
                }
                "Settings" => {
                    if let Some(window) = weak_window.upgrade() {
                        window.set_inspection_summary(format!(
                            "Parallel worker limit: {}\nRewrite limit per file: {}\nOverride with METACLEAN_WORKERS and METACLEAN_MAX_REWRITE_BYTES.\nPrivacy: files remain on this computer unless you explicitly start the private LAN host.",
                            worker_count(),
                            format_bytes(crate::processing::max_rewrite_bytes())
                        ).into());
                        window.set_status_message("Settings are local. Advanced limits use environment variables.".into());
                    }
                }
                _ => {}
            }
        }
    });

    window.run()?;
    if let Ok(mut host_slot) = host.lock() {
        if let Some(host) = host_slot.take() {
            host.stop();
        }
    }
    Ok(())
}
