//! Native Linux and Windows adapter for the shared MetaClean Rust core.

use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use rayon::prelude::*;
use rayon::ThreadPoolBuilder;
use walkdir::WalkDir;
use slint::ComponentHandle;

use crate::duplicates::{exact_groups, DuplicateGroup, HashedMedia};
use crate::hash::{hex_digest, sha256_reader};
use crate::lan::{start_host, HostHandle};
use crate::metadata::{self, MetadataReport};
use crate::identity::{FieldPolicy, IdentityField, IdentityProfile};
use crate::processing::{clean_to_copy, clean_and_replace_with_profile, clean_to_copy_with_profile};
use crate::{DuplicateGroupRow, DuplicateMemberRow, LanLink, MainWindow, MediaRow};

fn open_external_url(url: &str) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Only HTTP(S) private upload links can be opened.".into());
    }
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("rundll32.exe");
        command.args(["url.dll,FileProtocolHandler", url]);
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command.spawn().map(|_| ()).map_err(|error| format!("Could not open the default browser: {error}"))
}

#[cfg(target_os = "windows")]
fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let mut child = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not open the Windows clipboard: {error}"))?;
    let Some(mut input) = child.stdin.take() else {
        return Err("Windows clipboard input was unavailable.".into());
    };
    input.write_all(text.as_bytes()).map_err(|error| error.to_string())?;
    drop(input);
    let status = child.wait().map_err(|error| error.to_string())?;
    if status.success() { Ok(()) } else { Err("Windows did not accept the clipboard text.".into()) }
}

#[cfg(target_os = "linux")]
fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let candidates: [(&str, &[&str]); 3] = [
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (program, args) in candidates {
        let mut child = match Command::new(program).args(args)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Could not start {program}: {error}")),
        };
        let Some(mut input) = child.stdin.take() else {
            return Err(format!("{program} did not provide clipboard input."));
        };
        if let Err(error) = input.write_all(text.as_bytes()) {
            let _ = child.kill();
            return Err(format!("Could not write to {program}: {error}"));
        }
        drop(input);
        // Clipboard owners such as xclip stay alive while they own the
        // selection. Detach instead of waiting on a process that may be long-lived.
        drop(child);
        return Ok(());
    }
    Err("Clipboard support needs wl-copy (Wayland), xclip, or xsel (X11).".into())
}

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
    Audio,
    Document,
    Other,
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

fn media_kind(extension: &str) -> DesktopKind {
    match crate::library::classify_extension(extension) {
        crate::library::FileKind::Image => DesktopKind::Photo,
        crate::library::FileKind::Video => DesktopKind::Video,
        crate::library::FileKind::Audio => DesktopKind::Audio,
        crate::library::FileKind::Document => DesktopKind::Document,
        crate::library::FileKind::Other => DesktopKind::Other,
    }
}

fn can_clean_desktop_item(item: &DesktopItem) -> bool {
    if item.kind == DesktopKind::Video {
        // Let the content sniffer / sanitizer decide support. Unknown video
        // containers must be selectable so the result is visibly Unsupported.
        return true;
    }
    matches!(item.extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "mp3" | "flac" | "wav")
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
        .filter_entry(|entry| entry.depth() == 0 || !crate::library::is_noise_path(entry.path()))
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
        if crate::library::is_noise_path(entry.path()) {
            continue;
        }
        let kind = media_kind(extension);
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
        return Err(format!(
            "Could not inspect {inaccessible} paths in the selected folder. Duplicate scanning and Clean were stopped because some copies may be hidden by the current permissions."
        ));
    }
    Ok(items)
}

fn rows_for(items: &[DesktopItem], tab: &str, query: &str) -> Vec<MediaRow> {
    let query = query.trim().to_ascii_lowercase();
    items.iter()
        .filter(|item| match tab {
            "Videos" => item.kind == DesktopKind::Video,
            "Audio" => item.kind == DesktopKind::Audio,
            "Documents" => item.kind == DesktopKind::Document,
            "Other" => item.kind == DesktopKind::Other,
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
                DesktopKind::Audio => "Audio",
                DesktopKind::Document => "Document",
                DesktopKind::Other => "Other",
            }.into(),
            detail: item.detail().into(),
            state: "INDEXED".into(),
            thumbnail: slint::Image::default(),
            has_thumbnail: false,
            selected: false,
            can_clean: false,
        })
        .collect()
}

fn report_summary(report: &MetadataReport, _sha256: &str, bytes: u64) -> String {
    let mut categories = Vec::<&str>::new();
    let mut add = |label: &'static str| {
        if !categories.contains(&label) { categories.push(label); }
    };
    for finding in &report.findings {
        let group = finding.group.to_ascii_lowercase();
        let key = finding.key.to_ascii_lowercase();
        if group.contains("camera") || group.contains("lens") { add("Camera and lens details"); }
        if group.contains("creator") || group.contains("owner") || group.contains("copyright")
            || key.contains("artist") || key.contains("owner") || key.contains("copyright")
        { add("Names and creator details"); }
        if group.contains("software") || group.contains("social platform") || group.contains("social identifier") {
            add("Editing app and social app details");
        }
        if group.contains("capture time") || group.contains("description") || group.contains("image identifier")
            || group.contains("xmp") || group.contains("iptc") || group.contains("comment")
            || group.contains("document properties") || group.contains("document information")
        { add("Dates, descriptions and tags"); }
        if group.contains("audio") || group.contains("flac") || group.contains("ogg") || group.contains("wav info") {
            add("Music tags");
        }
        if finding.content_credentials || group.contains("content credentials") { add("Proof-of-origin details"); }
        if group.contains("document") || group.contains("pdf") || group.contains("ooxml") { add("Document details"); }
    }
    if categories.is_empty() {
        format!(
            "{} · {}\nNo supported details were found by this check. Some hidden or unsupported details may still remain.",
            report.format, format_bytes(bytes)
        )
    } else {
        format!("{} · {}\nFound: {}", report.format, format_bytes(bytes), categories.join(" · "))
    }
}

fn report_details(report: &MetadataReport, sha256: &str, bytes: u64) -> String {
    let mut lines = vec![
        format!("File type: {}", report.format),
        format!("File size: {}", format_bytes(bytes)),
        format!("SHA-256: {sha256}"),
    ];
    for finding in report.findings.iter().take(40) {
        let value: String = finding.value.chars().take(240).collect();
        lines.push(format!("{} · {}: {}", finding.group, finding.key, value));
        for evidence in finding.ai_evidence.iter().take(3) {
            lines.push(format!("Creation clue · {} · {:?}", evidence.label, evidence.confidence));
        }
        if finding.content_credentials {
            lines.push("Proof-of-origin details are present. Removing them is optional.".into());
        }
    }
    if report.findings.len() > 40 {
        lines.push(format!("… {} more details not shown", report.findings.len() - 40));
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

fn find_duplicate_groups(items: &[DesktopItem]) -> Result<Vec<DuplicateGroup>, String> {
    let pool = ThreadPoolBuilder::new()
        .num_threads(worker_count())
        .build()
        .map_err(|error| error.to_string())?;
    let results: Vec<Result<HashedMedia, String>> = pool.install(|| {
        items.par_iter().map(|item| {
            let file = File::open(&item.path)
                .map_err(|error| format!("{}: could not open for duplicate verification ({error})", item.name))?;
            let digest = sha256_reader(file)
                .map_err(|error| format!("{}: could not finish SHA-256 verification ({error})", item.name))?;
            Ok(HashedMedia {
                media_store_id: item.id(),
                display_name: item.name.clone(),
                size_bytes: digest.bytes_read,
                sha256: hex_digest(&digest.sha256),
            })
        }).collect()
    });
    let mut hashed = Vec::with_capacity(results.len());
    let mut failures = Vec::new();
    for result in results {
        match result {
            Ok(item) => hashed.push(item),
            Err(error) => failures.push(error),
        }
    }
    if !failures.is_empty() {
        return Err(format!(
            "Could not verify {} files, so duplicate cleanup was stopped: {}",
            failures.len(),
            failures.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    Ok(exact_groups(hashed))
}

fn duplicate_group_rows(groups: &[DuplicateGroup], selected_id: &str) -> Vec<DuplicateGroupRow> {
    groups.iter().take(500).enumerate().map(|(index, group)| DuplicateGroupRow {
        group_id: group.sha256.clone().into(),
        title: format!("Group {} · {} identical copies", index + 1, group.media.len()).into(),
        detail: format!(
            "KEEP: {} · {} extra copies · {} each",
            default_duplicate_keeper(group).map(|member| member.display_name.as_str()).unwrap_or("first verified copy"),
            group.media.len().saturating_sub(1),
            format_bytes(group.size_bytes)
        ).into(),
        selected: group.sha256 == selected_id,
    }).collect()
}

fn duplicate_member_rows(group: &DuplicateGroup, keep_id: &str) -> Vec<DuplicateMemberRow> {
    group.media.iter().map(|member| {
        let path = PathBuf::from(&member.media_store_id);
        let parent = path.parent().map(|path| path.display().to_string()).unwrap_or_default();
        DuplicateMemberRow {
            member_id: member.media_store_id.clone().into(),
            display_name: member.display_name.clone().into(),
            detail: format!("{} · {}", format_bytes(member.size_bytes), parent).into(),
            selected_to_keep: member.media_store_id == keep_id,
        }
    }).collect()
}

#[cfg(target_os = "windows")]
fn send_to_system_trash(path: &Path) -> Result<(), String> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName Microsoft.VisualBasic
[Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile(
  $env:METACLEAN_TRASH_PATH,
  [Microsoft.VisualBasic.FileIO.UIOption]::OnlyErrorDialogs,
  [Microsoft.VisualBasic.FileIO.RecycleOption]::SendToRecycleBin
)
"#;
    let output = Command::new("powershell.exe")
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("METACLEAN_TRASH_PATH", path.as_os_str())
        .output()
        .map_err(|error| format!("Could not start the Windows Recycle Bin service: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Windows Recycle Bin refused the file: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if path.exists() {
        return Err("Windows reported success, but the original path still exists.".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn send_to_system_trash(path: &Path) -> Result<(), String> {
    for (program, args) in [
        ("gio", &["trash", "--"][..]),
        ("trash-put", &["--"][..]),
    ] {
        let output = match Command::new(program)
            .args(args)
            .arg(path)
            .output()
        {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Could not start {program}: {error}")),
        };
        if !output.status.success() {
            return Err(format!(
                "{program} could not move the file to Trash: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        if path.exists() {
            return Err(format!("{program} reported success, but the original path still exists."));
        }
        return Ok(());
    }
    Err("No Linux Trash service was found. Install a desktop Trash provider (gio) or trash-cli. The file was not deleted.".into())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn send_to_system_trash(_path: &Path) -> Result<(), String> {
    Err("This platform does not expose a supported system Trash service. No files were deleted.".into())
}

fn is_legacy_duplicate_review_path(path: &str) -> bool {
    Path::new(path).components().any(|component| {
        let name = component.as_os_str().to_string_lossy().to_ascii_lowercase();
        name == "metaclean duplicate review" || name == ".metaclean-duplicate-review"
    })
}

fn default_duplicate_keeper(group: &DuplicateGroup) -> Option<&HashedMedia> {
    group.media.iter()
        .find(|member| !is_legacy_duplicate_review_path(&member.media_store_id))
        .or_else(|| group.media.first())
}

fn move_duplicates_to_trash_with<F>(
    root: &Path,
    groups: &[DuplicateGroup],
    preferred_keep_ids: &std::collections::HashSet<String>,
    mut send_to_trash: F,
) -> Result<(usize, Vec<String>), String>
where
    F: FnMut(&Path) -> Result<(), String>,
{
    let mut moved = 0usize;
    let mut skipped = Vec::new();
    for group in groups {
        let keeper = group.media.iter()
            .find(|member| preferred_keep_ids.contains(&member.media_store_id))
            .or_else(|| default_duplicate_keeper(group));
        let Some(keeper) = keeper else { continue; };

        let keeper_path = PathBuf::from(&keeper.media_store_id);
        let keeper_valid = keeper_path.starts_with(root)
            && fs::symlink_metadata(&keeper_path).is_ok_and(|metadata| metadata.file_type().is_file() && metadata.len() == keeper.size_bytes)
            && File::open(&keeper_path).and_then(sha256_reader).is_ok_and(|digest| {
                digest.bytes_read == keeper.size_bytes && hex_digest(&digest.sha256) == group.sha256
            });
        if !keeper_valid {
            for member in group.media.iter().filter(|member| member.media_store_id != keeper.media_store_id) {
                skipped.push(format!("{} · chosen KEEP copy changed or is no longer available", member.display_name));
            }
            continue;
        }

        for member in group.media.iter().filter(|member| member.media_store_id != keeper.media_store_id) {
            let source = PathBuf::from(&member.media_store_id);
            if !source.starts_with(root) {
                skipped.push(format!("{} · outside the selected library", member.display_name));
                continue;
            }
            let metadata = match fs::symlink_metadata(&source) {
                Ok(metadata) if metadata.file_type().is_file() => metadata,
                _ => {
                    skipped.push(format!("{} · no longer a regular file", member.display_name));
                    continue;
                }
            };
            if metadata.len() != member.size_bytes {
                skipped.push(format!("{} · size changed since the scan", member.display_name));
                continue;
            }
            let digest = match File::open(&source).and_then(sha256_reader) {
                Ok(digest) => digest,
                Err(error) => {
                    skipped.push(format!("{} · could not verify: {error}", member.display_name));
                    continue;
                }
            };
            if digest.bytes_read != member.size_bytes || hex_digest(&digest.sha256) != group.sha256 {
                skipped.push(format!("{} · contents changed since the scan", member.display_name));
                continue;
            }
            match send_to_trash(&source) {
                Ok(()) if !source.exists() => moved += 1,
                Ok(()) => skipped.push(format!("{} · system Trash left the original in place", member.display_name)),
                Err(error) => skipped.push(format!("{} · {error}", member.display_name)),
            }
        }
    }
    Ok((moved, skipped))
}

fn move_duplicates_to_trash(
    root: &Path,
    groups: &[DuplicateGroup],
    preferred_keep_ids: &std::collections::HashSet<String>,
) -> Result<(usize, Vec<String>), String> {
    move_duplicates_to_trash_with(root, groups, preferred_keep_ids, send_to_system_trash)
}

/// Every Clean entry point performs an exact-hash pass before rewriting. It
/// keeps a requested source when it belongs to a group, otherwise the first
/// stable member; unverifiable extras remain untouched and block the clean.
fn clean_duplicate_preflight(
    root: &Path,
    preferred_keep_ids: &[String],
) -> Result<usize, String> {
    let scanned = scan_library(root)?;
    let groups = find_duplicate_groups(&scanned)?;
    if groups.is_empty() {
        return Ok(0);
    }
    let preferred: std::collections::HashSet<String> = preferred_keep_ids.iter().cloned().collect();
    let (moved, skipped) = move_duplicates_to_trash(root, &groups, &preferred)?;
    if !skipped.is_empty() {
        return Err(format!(
            "Moved {moved} duplicate copies to system Trash, but {} could not be moved: {}. Clean was stopped.",
            skipped.len(),
            skipped.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    Ok(moved)
}

fn profile_field(value: String, policy: &str) -> FieldPolicy {
    match policy {
        "Keep" => FieldPolicy::Preserve,
        "Pseudonymize" => FieldPolicy::Pseudonymize,
        "Remove" => FieldPolicy::Remove,
        _ if value.trim().is_empty() => FieldPolicy::Remove,
        _ => FieldPolicy::Replace(value),
    }
}

fn policy_label(policy: &FieldPolicy) -> &'static str {
    match policy {
        FieldPolicy::Preserve => "Keep",
        FieldPolicy::Remove => "Remove",
        FieldPolicy::Replace(_) => "Replace",
        FieldPolicy::Pseudonymize => "Pseudonymize",
    }
}

fn profile_from_controls(window: &MainWindow) -> IdentityProfile {
    let mut profile = IdentityProfile::privacy_clean();
    let name = window.get_identity_profile_name().to_string();
    if !name.trim().is_empty() {
        profile.name = name;
    }
    profile.salt = local_installation_salt();
    for (field, value, policy) in [
        (IdentityField::Make, window.get_camera_make().to_string(), window.get_make_policy().to_string()),
        (IdentityField::Model, window.get_camera_model().to_string(), window.get_model_policy().to_string()),
        (IdentityField::Software, window.get_identity_software().to_string(), window.get_software_policy().to_string()),
        (IdentityField::Creator, window.get_identity_creator().to_string(), window.get_creator_policy().to_string()),
        (IdentityField::Copyright, window.get_identity_copyright().to_string(), window.get_copyright_policy().to_string()),
        (IdentityField::Description, window.get_identity_description().to_string(), window.get_description_policy().to_string()),
        (IdentityField::CaptureTime, window.get_identity_capture_time().to_string(), window.get_capture_time_policy().to_string()),
        (IdentityField::ImageUniqueId, window.get_identity_image_unique_id().to_string(), window.get_image_unique_id_policy().to_string()),
        (IdentityField::OwnerName, window.get_identity_owner_name().to_string(), window.get_owner_name_policy().to_string()),
        (IdentityField::CameraSerialNumber, window.get_identity_camera_serial().to_string(), window.get_camera_serial_policy().to_string()),
        (IdentityField::LensMake, window.get_identity_lens_make().to_string(), window.get_lens_make_policy().to_string()),
        (IdentityField::LensModel, window.get_identity_lens_model().to_string(), window.get_lens_model_policy().to_string()),
        (IdentityField::LensSerialNumber, window.get_identity_lens_serial().to_string(), window.get_lens_serial_policy().to_string()),
    ] {
        profile.set_policy(field, profile_field(value, &policy));
    }
    profile
}

fn local_installation_salt() -> String {
    crate::identity::installation_salt()
}

fn refresh_profile_names(window: &MainWindow) {
    let mut names = vec![slint::SharedString::from("Custom")];
    if let Ok(saved) = crate::identity::list_saved_profiles() {
        names.extend(saved.into_iter().map(slint::SharedString::from));
    }
    window.set_profile_names(slint::ModelRc::from(names.as_slice()));
}

fn populate_profile_controls(window: &MainWindow, profile: &IdentityProfile) {
    let value = |field: IdentityField| -> String {
        match profile.fields.get(&field) {
            Some(FieldPolicy::Replace(value)) => value.clone(),
            _ => String::new(),
        }
    };
    let policy = |field: IdentityField| -> &'static str {
        profile.fields.get(&field).map(policy_label).unwrap_or("Remove")
    };
    window.set_identity_profile_name(profile.name.clone().into());
    window.set_camera_make(value(IdentityField::Make).into());
    window.set_make_policy(policy(IdentityField::Make).into());
    window.set_camera_model(value(IdentityField::Model).into());
    window.set_model_policy(policy(IdentityField::Model).into());
    window.set_identity_software(value(IdentityField::Software).into());
    window.set_software_policy(policy(IdentityField::Software).into());
    window.set_identity_creator(value(IdentityField::Creator).into());
    window.set_creator_policy(policy(IdentityField::Creator).into());
    window.set_identity_copyright(value(IdentityField::Copyright).into());
    window.set_copyright_policy(policy(IdentityField::Copyright).into());
    window.set_identity_description(value(IdentityField::Description).into());
    window.set_description_policy(policy(IdentityField::Description).into());
    window.set_identity_capture_time(value(IdentityField::CaptureTime).into());
    window.set_capture_time_policy(policy(IdentityField::CaptureTime).into());
    window.set_identity_image_unique_id(value(IdentityField::ImageUniqueId).into());
    window.set_image_unique_id_policy(policy(IdentityField::ImageUniqueId).into());
    window.set_identity_owner_name(value(IdentityField::OwnerName).into());
    window.set_owner_name_policy(policy(IdentityField::OwnerName).into());
    window.set_identity_camera_serial(value(IdentityField::CameraSerialNumber).into());
    window.set_camera_serial_policy(policy(IdentityField::CameraSerialNumber).into());
    window.set_identity_lens_make(value(IdentityField::LensMake).into());
    window.set_lens_make_policy(policy(IdentityField::LensMake).into());
    window.set_identity_lens_model(value(IdentityField::LensModel).into());
    window.set_lens_model_policy(policy(IdentityField::LensModel).into());
    window.set_identity_lens_serial(value(IdentityField::LensSerialNumber).into());
    window.set_lens_serial_policy(policy(IdentityField::LensSerialNumber).into());
}

fn start_profile_copy(
    item: DesktopItem,
    profile: IdentityProfile,
    remove_content_credentials: bool,
    items: Arc<Mutex<Vec<DesktopItem>>>,
    root: Arc<Mutex<Option<PathBuf>>>,
    weak: slint::Weak<MainWindow>,
) {
    if let Some(window) = weak.upgrade() {
        window.set_status_message(format!("Checking duplicates before cleaning with '{}'…", profile.name).into());
    }
    std::thread::spawn(move || {
        let Some(selected_root) = root.lock().ok().and_then(|value| value.clone()) else {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(window) = weak.upgrade() {
                    window.set_status_message("Choose a library folder before cleaning. No files were changed.".into());
                }
            });
            return;
        };
        let moved_before = match clean_duplicate_preflight(&selected_root, &[item.id()]) {
            Ok(moved) => moved,
            Err(error) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak.upgrade() {
                        window.set_activity_summary(format!("NOT CLEANED · {error}").into());
                        window.set_status_kind("warning".into());
                        window.set_status_kind("warning".into());
                        window.set_status_message(format!("NOT CLEANED · {error}").into());
                    }
                });
                return;
            }
        };
        if moved_before > 0
            && let Ok(scanned) = scan_library(&selected_root)
            && let Ok(mut saved) = items.lock()
        {
            *saved = scanned;
        }

        let destination = clean_copy_destination(&item.path);
        let clean_result = clean_to_copy_with_profile(&item.path, &destination, &profile, remove_content_credentials);
        let result = match clean_result {
            Err(error) => Err(error.to_string()),
            Ok(summary) => match clean_duplicate_preflight(&selected_root, &[summary.output_path.to_string_lossy().to_string()]) {
                Ok(moved_after) => Ok((summary, moved_after, None)),
                Err(error) => Ok((summary, 0, Some(error))),
            },
        };
        if let Ok(scanned) = scan_library(&selected_root)
            && let Ok(mut saved) = items.lock()
        {
            *saved = scanned;
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = weak.upgrade() {
                match result {
                    Ok((summary, moved_after, None)) if !summary.changed => {
                        window.set_status_message(format!(
                            "KEEP · {} already matches the selected profile. No extra output was created. {} duplicate copies moved to system Trash.",
                            item.name, moved_before + moved_after
                        ).into());
                    }
                    Ok((summary, moved_after, None)) => window.set_status_message(format!(
                        "CLEANED · '{}' verified · {} · {} bytes · {} metadata findings reduced. {} duplicate copies moved to system Trash; source retained as recovery copy.",
                        profile.name, summary.output_path.display(), summary.output_bytes, summary.removed_segments,
                        moved_before + moved_after
                    ).into()),
                    Ok((summary, _, Some(error))) => window.set_status_message(format!(
                        "{} · Profile '{}' verified, but duplicate cleanup is incomplete: {error}",
                        if summary.changed { "CLEANED" } else { "KEEP" }, profile.name
                    ).into()),
                    Err(error) => window.set_status_message(format!(
                        "NOT CLEANED · Profile '{}' could not be applied: {error}.",
                        profile.name
                    ).into()),
                }
            }
        });
    });
}

fn start_profile_replace(
    item: DesktopItem,
    profile: IdentityProfile,
    remove_content_credentials: bool,
    items: Arc<Mutex<Vec<DesktopItem>>>,
    root: Arc<Mutex<Option<PathBuf>>>,
    weak: slint::Weak<MainWindow>,
) {
    if let Some(window) = weak.upgrade() {
        window.set_status_message(format!("Checking duplicates before replacing with '{}'…", profile.name).into());
    }
    std::thread::spawn(move || {
        let Some(selected_root) = root.lock().ok().and_then(|value| value.clone()) else { return; };
        let moved = match clean_duplicate_preflight(&selected_root, &[item.id()]) {
            Ok(moved) => moved,
            Err(error) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak.upgrade() {
                        window.set_status_message(format!("NOT CLEANED · {error}").into());
                    }
                });
                return;
            }
        };
        let result = clean_and_replace_with_profile(&item.path, &profile, remove_content_credentials)
            .map_err(|error| error.to_string())
            .and_then(|summary| {
                let moved_after = clean_duplicate_preflight(&selected_root, &[item.id()])?;
                Ok((summary, moved_after))
            });
        if let Ok(scanned) = scan_library(&selected_root)
            && let Ok(mut saved) = items.lock()
        {
            *saved = scanned;
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = weak.upgrade() {
                match result {
                    Ok((summary, moved_after)) => window.set_status_message(format!(
                        "CLEANED · Profile '{}' verified and replaced · recovery backup: {} · {} duplicate copies moved to system Trash.",
                        profile.name,
                        summary.backup_path.map(|path| path.display().to_string())
                            .unwrap_or_else(|| "not required; the file already matched the selected profile".into()),
                        moved + moved_after
                    ).into()),
                    Err(error) => window.set_status_message(format!("NOT FULLY COMPLETE · Profile replace or duplicate cleanup failed: {error}").into()),
                }
            }
        });
    });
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
                let scanned_for_ui = scanned.clone();
                let summary = format!(
                    "Indexed {} supported media files · {} photos · {} videos. Scanning is read-only.",
                    scanned.len(), photos, videos
                );
                let status = format!("Index complete · {} files · {} parallel workers available", scanned.len(), worker_count());
                let root_text = root.display().to_string();
                if let Ok(mut saved) = items.lock() {
                    *saved = scanned;
                }
                // Slint image handles are UI-thread-only. Build MediaRow (which
                // contains image values) inside the event-loop callback instead
                // of moving a Vec<MediaRow> across threads.
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak_update.upgrade() {
                        let rows = rows_for(&scanned_for_ui, &tab, &query);
                        window.set_photo_count(photos.to_string().into());
                        window.set_video_count(videos.to_string().into());
                        window.set_gallery_summary(summary.into());
                        window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                        window.set_active_tab(tab.into());
                        window.set_root_path(root_text.into());
                        window.set_status_message(status.into());
                        window.set_selected_media_id("".into());
                        window.set_selected_media_name("".into());
                        window.set_has_selection(false);
                        window.set_can_delete_selected(false);
                        window.set_can_clean_selected(false);
                        window.set_can_edit_identity(false);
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

fn start_folder_monitor(
    folder: PathBuf,
    weak_window: slint::Weak<MainWindow>,
    interval: Duration,
    remove_content_credentials: bool,
    notifications_enabled: bool,
) -> Result<crate::monitor::MonitorHandle, String> {
    crate::monitor::MonitorHandle::start(folder, interval, move |path| {
        let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "mp3" | "flac" | "wav" | "docx" | "xlsx" | "pptx") {
            return;
        }
        let destination = clean_copy_destination(&path);
        let result = clean_to_copy(&path, &destination, remove_content_credentials);
        if notifications_enabled && let Ok(summary) = result.as_ref() {
                let _ = crate::notifications::send(
                    "MetaClean · verified copy created",
                    &format!("{} · {} metadata segments removed", summary.output_path.display(), summary.removed_segments),
                );
        }
        let weak_for_update = weak_window.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = weak_for_update.upgrade() {
                match result {
                    Ok(summary) => {
                        window.set_monitor_summary(format!("Monitoring is on · latest verified output: {}", summary.output_path.display()).into());
                        window.set_status_message(format!("New or modified file processed · {} metadata segments removed.", summary.removed_segments).into());
                    }
                    Err(error) => {
                        window.set_monitor_summary(format!("Monitoring is on · last file needs review: {error}").into());
                        window.set_status_message("Automatic clean was skipped; source file was not changed.".into());
                    }
                }
            }
        });
    })
}

pub fn run() -> Result<(), Box<dyn Error>> {
    let window = MainWindow::new()?;
    window.set_is_desktop(true);
    window.set_rewrite_limit_label(format_bytes(crate::processing::max_rewrite_bytes()).into());
    window.set_activity_summary("No completed operations yet. Choose a library folder, select a file to inspect or clean it, or run an exact duplicate scan.".into());
    window.set_duplicate_action_label("Move extra copies to system Trash".into());
    window.set_lan_available(true);
    window.set_lan_running(false);
    window.set_source_action_label("Choose library folder".into());
    window.set_status_message("Choose a media folder to start a local index.".into());
    window.set_gallery_summary("Select a folder containing photos and videos. MetaClean reads files locally.".into());
    window.set_lan_summary("LAN hosting is off. Start it only when you want to receive files from a trusted private network.".into());

    let settings_path = crate::settings::desktop_settings_path();
    let initial_settings = crate::settings::AppSettings::load_or_default(&settings_path);
    let root_value = initial_settings.library_root.clone().map(PathBuf::from);
    window.set_remove_content_credentials(initial_settings.remove_content_credentials);
    window.set_notifications_enabled(initial_settings.notifications_enabled);
    if let Some(folder) = root_value.as_ref() {
        window.set_root_path(folder.display().to_string().into());
    }
    window.set_monitor_summary(if initial_settings.monitor_enabled {
        "Automatic folder monitoring is configured and will resume for the saved library.".into()
    } else {
        "Automatic folder monitoring is off.".into()
    });

    let settings: Arc<Mutex<crate::settings::AppSettings>> = Arc::new(Mutex::new(initial_settings));
    let items: Arc<Mutex<Vec<DesktopItem>>> = Arc::new(Mutex::new(Vec::new()));
    let duplicate_groups: Arc<Mutex<Vec<DuplicateGroup>>> = Arc::new(Mutex::new(Vec::new()));
    let root: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(root_value));
    let host: Arc<Mutex<Option<HostHandle>>> = Arc::new(Mutex::new(None));
    let monitor: Arc<Mutex<Option<crate::monitor::MonitorHandle>>> = Arc::new(Mutex::new(None));
    let loaded_profile: Arc<Mutex<Option<IdentityProfile>>> = Arc::new(Mutex::new(None));
    refresh_profile_names(&window);
    let weak = window.as_weak();

    window.on_action({
        let items = Arc::clone(&items);
        let duplicate_groups = Arc::clone(&duplicate_groups);
        let root = Arc::clone(&root);
        let host = Arc::clone(&host);
        let monitor = Arc::clone(&monitor);
        let settings = Arc::clone(&settings);
        let settings_path = settings_path.clone();
        let loaded_profile = Arc::clone(&loaded_profile);
        let weak_window = weak.clone();
        move |action| {
            let action = action.to_string();
            match action.as_str() {
                "grant-media-access" => {
                    if let Some(folder) = rfd::FileDialog::new().set_title("Choose MetaClean library folder").pick_folder() {
                        if let Ok(mut selected_root) = root.lock() {
                            *selected_root = Some(folder.clone());
                        }
                        if let Ok(mut saved_settings) = settings.lock() {
                            saved_settings.library_root = Some(folder.display().to_string());
                            let _ = saved_settings.save(&settings_path);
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
                    }
                }
                "Photos" | "Videos" | "Audio" | "Documents" | "Other" | "Gallery" => {
                    let tab = match action.as_str() {
                        "Videos" => "Videos",
                        "Audio" => "Audio",
                        "Documents" => "Documents",
                        "Other" => "Other",
                        _ => "Photos",
                    };
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    let query = weak_window.upgrade().map(|window| window.get_search_query().to_string()).unwrap_or_default();
                    let rows = rows_for(&saved, tab, &query);
                    if let Some(window) = weak_window.upgrade() {
                        window.set_active_tab(tab.into());
                        window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                        window.set_status_message(format!("Showing {} {} · {} files indexed", rows.len(), tab.to_ascii_lowercase(), saved.len()).into());
                    }
                }
                "search" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let tab = window.get_active_tab().to_string();
                    let query = window.get_search_query().to_string();
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    let rows = rows_for(&saved, &tab, &query);
                    window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                    window.set_status_message(if query.trim().is_empty() {
                        format!("Showing {} {} · {} files indexed", rows.len(), tab.to_ascii_lowercase(), saved.len()).into()
                    } else {
                        format!("{} matches for '{}' · {} files indexed", rows.len(), query.trim(), saved.len()).into()
                    });
                }
                "select-media" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let id = window.get_selected_media_id().to_string();
                    let Some(item) = selected_item(&items, &id) else {
                        window.set_inspection_summary("This item is no longer in the index. Scan the library again.".into());
                        return;
                    };
                    window.set_has_selection(true);
                    window.set_show_file_details(false);
                    window.set_cleaning_style("Remove".into());
                    window.set_can_delete_selected(true);
                    window.set_can_clean_selected(can_clean_desktop_item(&item));
                    window.set_can_edit_identity(item.kind == DesktopKind::Photo && matches!(item.extension.as_str(), "jpg" | "jpeg" | "png" | "webp"));
                    window.set_status_kind("neutral".into());
                    window.set_status_message(format!("Inspecting {}…", item.name).into());
                    window.set_inspection_summary("Checking which details are stored in this file…".into());
                    window.set_file_details_summary("".into());
                    window.set_selected_preview(slint::Image::default());
                    let weak_inspect = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = (|| -> Result<(MetadataReport, String, u64, Option<crate::preview::Thumbnail>), String> {
                            let file = File::open(&item.path).map_err(|error| error.to_string())?;
                            let preview_file = file.try_clone().map_err(|error| error.to_string())?;
                            let preview = crate::preview::from_file(preview_file).ok();
                            let hash_file = file.try_clone().map_err(|error| error.to_string())?;
                            let digest = sha256_reader(hash_file).map_err(|error| error.to_string())?;
                            let report = metadata::inspect_file(&file).map_err(|error| error.to_string())?;
                            Ok((report, hex_digest(&digest.sha256), digest.bytes_read, preview))
                        })();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_inspect.upgrade() {
                                match result {
                                    Ok((report, hash, bytes, preview)) => {
                                        if let Some(thumbnail) = preview {
                                            let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                                &thumbnail.rgba, thumbnail.width, thumbnail.height
                                            );
                                            window.set_selected_preview(slint::Image::from_rgba8(pixels));
                                        }
                                        window.set_inspection_summary(report_summary(&report, &hash, bytes).into());
                                        window.set_file_details_summary(report_details(&report, &hash, bytes).into());
                                        window.set_status_message("File checked. Choose what to do with its details.".into());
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
                "delete-confirmed" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let id = window.get_selected_media_id().to_string();
                    let Some(item) = selected_item(&items, &id) else {
                        window.set_can_delete_selected(false);
                        window.set_status_message("The selected file is no longer in the library. Scan again.".into());
                        return;
                    };
                    window.set_can_delete_selected(false);
                    window.set_status_message("Checking the selected file before deletion…".into());
                    let items_after = Arc::clone(&items);
                    let weak_delete = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = (|| -> Result<(), String> {
                            let current = std::fs::symlink_metadata(&item.path).map_err(|error| error.to_string())?;
                            if !current.file_type().is_file() || current.len() != item.size_bytes {
                                return Err("The file changed or is no longer a regular file. It was not deleted.".into());
                            }
                            let modified = current.modified().ok()
                                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                                .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
                                .unwrap_or_default();
                            if modified != item.modified_epoch_seconds {
                                return Err("The file changed after it was indexed. It was not deleted; scan again.".into());
                            }
                            std::fs::remove_file(&item.path).map_err(|error| error.to_string())?;
                            Ok(())
                        })();
                        if result.is_ok() && let Ok(mut saved) = items_after.lock() {
                            saved.retain(|entry| entry.path != item.path);
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_delete.upgrade() {
                                match result {
                                    Ok(()) => {
                                        window.set_has_selection(false);
                                        window.set_selected_media_id("".into());
                                        window.set_selected_media_name("".into());
                                        window.set_inspection_summary("The selected original was deleted after the hold confirmation.".into());
                                        window.set_status_message("File deleted. This is normal filesystem deletion, not secure erasure.".into());
                                        let saved = items_after.lock().map(|items| items.clone()).unwrap_or_default();
                                        let tab = window.get_active_tab().to_string();
                                        let query = window.get_search_query().to_string();
                                        let rows = rows_for(&saved, &tab, &query);
                                        window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                                    }
                                    Err(error) => window.set_status_message(format!("Deletion skipped: {error}").into()),
                                }
                            }
                        });
                    });
                }
                "toggle-c2pa-removal" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let enabled = window.get_remove_content_credentials();
                    if let Ok(mut saved_settings) = settings.lock() {
                        saved_settings.remove_content_credentials = enabled;
                        let _ = saved_settings.save(&settings_path);
                    }
                    window.set_status_message(if enabled {
                        "Proof-of-origin details will be removed from the new copy.".into()
                    } else {
                        "Proof-of-origin details will be kept.".into()
                    });
                }
                "clean-copy" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    if !window.get_can_clean_selected() {
                        window.set_status_kind("warning".into());
                        window.set_status_message("Not cleaned — unsupported container".into());
                        return;
                    }
                    let id = window.get_selected_media_id().to_string();
                    let remove_content_credentials = window.get_remove_content_credentials();
                    if let Ok(mut saved_settings) = settings.lock() {
                        saved_settings.remove_content_credentials = remove_content_credentials;
                        let _ = saved_settings.save(&settings_path);
                    }
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let Some(selected_root) = root.lock().ok().and_then(|value| value.clone()) else {
                        window.set_status_kind("neutral".into());
                        window.set_status_message("Choose a library folder before cleaning.".into());
                        return;
                    };
                    window.set_status_message("Checking exact duplicates before cleaning…".into());
                    let notifications_enabled = settings.lock().map(|value| value.notifications_enabled).unwrap_or(true);
                    let weak_clean = weak_window.clone();
                    let items_after = Arc::clone(&items);
                    std::thread::spawn(move || {
                        let moved_before = match clean_duplicate_preflight(&selected_root, &[item.id()]) {
                            Ok(moved) => moved,
                            Err(error) => {
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(window) = weak_clean.upgrade() {
                                        window.set_activity_summary(format!("NOT CLEANED · {error}").into());
                                        window.set_status_message(format!("NOT CLEANED · {error}").into());
                                    }
                                });
                                return;
                            }
                        };
                        if moved_before > 0
                            && let Ok(scanned) = scan_library(&selected_root)
                            && let Ok(mut saved) = items_after.lock()
                        {
                            *saved = scanned;
                        }
                        let destination = clean_copy_destination(&item.path);
                        let clean_result = clean_to_copy(&item.path, &destination, remove_content_credentials);
                        let result = match clean_result {
                            Err(error) => Err(error.to_string()),
                            Ok(summary) => match clean_duplicate_preflight(
                                &selected_root,
                                &[summary.output_path.to_string_lossy().to_string()]
                            ) {
                                Ok(moved_after) => Ok((summary, moved_after, None)),
                                Err(error) => Ok((summary, 0, Some(error))),
                            },
                        };
                        if let Ok(scanned) = scan_library(&selected_root)
                            && let Ok(mut saved) = items_after.lock()
                        {
                            *saved = scanned;
                        }
                        if notifications_enabled && let Ok((summary, _, _)) = result.as_ref() {
                            let _ = crate::notifications::send(
                                "MetaClean · cleaning finished",
                                &format!("{} · {} metadata segments removed", summary.output_path.display(), summary.removed_segments),
                            );
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_clean.upgrade() {
                                match result {
                                    Ok((summary, moved_after, None)) if !summary.changed => {
                                        let message = format!(
                                            "KEEP · {} already has no supported removable metadata. No new copy was created. {} duplicate copies moved to system Trash.",
                                            item.name, moved_before + moved_after
                                        );
                                        window.set_activity_summary(message.clone().into());
                                        window.set_status_message(message.into());
                                    }
                                    Ok((summary, moved_after, None)) => {
                                        let previous = window.get_clean_count().parse::<u64>().unwrap_or(0);
                                        window.set_clean_count(previous.saturating_add(1).to_string().into());
                                        let message = format!(
                                            "CLEANED · {} · {} bytes · {} metadata segments removed. {} duplicate copies moved to system Trash; original kept as a recovery copy.",
                                            summary.output_path.display(), summary.output_bytes, summary.removed_segments,
                                            moved_before + moved_after
                                        );
                                        window.set_activity_summary(message.clone().into());
                                        window.set_status_message(message.into());
                                    }
                                    Ok((summary, _, Some(error))) => {
                                        if summary.changed {
                                            let previous = window.get_clean_count().parse::<u64>().unwrap_or(0);
                                            window.set_clean_count(previous.saturating_add(1).to_string().into());
                                        }
                                        let status = format!(
                                            "{} · verified output {} was saved, but duplicate cleanup is incomplete: {error}",
                                            if summary.changed { "CLEANED" } else { "KEEP" },
                                            summary.output_path.display()
                                        );
                                        window.set_activity_summary(status.clone().into());
                                        window.set_status_message(status.into());
                                    }
                                    Err(error) => {
                                        window.set_activity_summary(format!("NOT CLEANED · {error}").into());
                                        window.set_status_message(format!("NOT CLEANED · {error}").into());
                                    },
                                }
                            }
                        });
                    });
                }
                "replace-confirmed" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let id = window.get_selected_media_id().to_string();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let selected_name = window.get_selected_profile_name().to_string();
                    let profile = if selected_name != "Custom" {
                        crate::identity::load_profile(&selected_name).ok()
                    } else {
                        loaded_profile.lock().ok().and_then(|saved| saved.clone())
                            .or_else(|| Some(profile_from_controls(&window)))
                    };
                    let Some(profile) = profile else {
                        window.set_status_message("Selected saved profile could not be loaded; original left unchanged.".into());
                        return;
                    };
                    start_profile_replace(item, profile, window.get_remove_content_credentials(), Arc::clone(&items), Arc::clone(&root), weak_window.clone());
                }
                "identity-custom" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let id = window.get_selected_media_id().to_string();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let profile = profile_from_controls(&window);
                    let remove_content_credentials = window.get_remove_content_credentials();
                    window.set_selected_profile_name("Custom".into());
                    if let Ok(mut saved) = loaded_profile.lock() {
                        *saved = Some(profile.clone());
                    }
                    start_profile_copy(item, profile, remove_content_credentials, Arc::clone(&items), Arc::clone(&root), weak_window.clone());
                }
                "identity-generic" => {
                    let id = weak_window.upgrade().map(|window| window.get_selected_media_id().to_string()).unwrap_or_default();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let profile = IdentityProfile::generic_camera();
                    let remove_content_credentials = weak_window.upgrade().map(|window| window.get_remove_content_credentials()).unwrap_or(false);
                    if let Some(window) = weak_window.upgrade() {
                        window.set_selected_profile_name("Custom".into());
                        window.set_identity_profile_name(profile.name.clone().into());
                    }
                    if let Ok(mut saved) = loaded_profile.lock() {
                        *saved = Some(profile.clone());
                    }
                    start_profile_copy(item, profile, remove_content_credentials, Arc::clone(&items), Arc::clone(&root), weak_window.clone());
                }
                "identity-pseudonym" => {
                    let id = weak_window.upgrade().map(|window| window.get_selected_media_id().to_string()).unwrap_or_default();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let profile = IdentityProfile::pseudonymized(local_installation_salt());
                    let remove_content_credentials = weak_window.upgrade().map(|window| window.get_remove_content_credentials()).unwrap_or(false);
                    if let Some(window) = weak_window.upgrade() {
                        window.set_selected_profile_name("Custom".into());
                        window.set_identity_profile_name(profile.name.clone().into());
                    }
                    if let Ok(mut saved) = loaded_profile.lock() {
                        *saved = Some(profile.clone());
                    }
                    start_profile_copy(item, profile, remove_content_credentials, Arc::clone(&items), Arc::clone(&root), weak_window.clone());
                }
                "identity-remove" => {
                    let id = weak_window.upgrade().map(|window| window.get_selected_media_id().to_string()).unwrap_or_default();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let profile = IdentityProfile::privacy_clean();
                    let remove_content_credentials = weak_window.upgrade().map(|window| window.get_remove_content_credentials()).unwrap_or(false);
                    if let Some(window) = weak_window.upgrade() {
                        window.set_selected_profile_name("Custom".into());
                        window.set_identity_profile_name(profile.name.clone().into());
                    }
                    if let Ok(mut saved) = loaded_profile.lock() {
                        *saved = Some(profile.clone());
                    }
                    start_profile_copy(item, profile, remove_content_credentials, Arc::clone(&items), Arc::clone(&root), weak_window.clone());
                }
                "identity-save" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let profile = profile_from_controls(&window);
                    match crate::identity::save_profile(&profile) {
                        Ok(path) => {
                            refresh_profile_names(&window);
                            let selected = path.file_stem().and_then(|value| value.to_str()).unwrap_or("Custom").replace('-', " ");
                            window.set_selected_profile_name(selected.clone().into());
                            if let Ok(mut saved) = loaded_profile.lock() {
                                *saved = Some(profile.clone());
                            }
                            window.set_status_message(format!("Saved these cleaning choices as '{}'.", profile.name).into());
                        }
                        Err(error) => window.set_status_message(format!("Profile could not be saved: {error}").into()),
                    }
                }
                "identity-refresh-profiles" => {
                    if let Some(window) = weak_window.upgrade() {
                        refresh_profile_names(&window);
                        window.set_status_message("Saved choices refreshed.".into());
                    }
                }
                "identity-load-saved" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let name = window.get_selected_profile_name().to_string();
                    match crate::identity::load_profile(&name) {
                        Ok(profile) => {
                            populate_profile_controls(&window, &profile);
                            if let Ok(mut saved) = loaded_profile.lock() {
                                *saved = Some(profile.clone());
                            }
                            window.set_status_message(format!("Loaded saved choices '{}'.", profile.name).into());
                        }
                        Err(error) => window.set_status_message(format!("Could not load saved profile: {error}").into()),
                    }
                }
                "identity-apply-saved" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let id = window.get_selected_media_id().to_string();
                    let Some(item) = selected_item(&items, &id) else { return; };
                    let selected_name = window.get_selected_profile_name().to_string();
                    let profile = if selected_name == "Custom" {
                        loaded_profile.lock().ok().and_then(|saved| saved.clone())
                    } else {
                        crate::identity::load_profile(&selected_name).ok()
                    };
                    let Some(profile) = profile else {
                        window.set_status_message("Select or load a saved profile first.".into());
                        return;
                    };
                    if let Ok(mut saved) = loaded_profile.lock() {
                        *saved = Some(profile.clone());
                    }
                    start_profile_copy(item, profile, window.get_remove_content_credentials(), Arc::clone(&items), Arc::clone(&root), weak_window.clone());
                }
                "duplicates" | "Activity" => {
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    let groups_store = Arc::clone(&duplicate_groups);
                    if let Some(window) = weak_window.upgrade() {
                        window.set_duplicate_groups(slint::ModelRc::from(Vec::<DuplicateGroupRow>::new().as_slice()));
                        window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                        window.set_selected_duplicate_group_id("".into());
                        window.set_selected_duplicate_keep_id("".into());
                        window.set_duplicate_all_selected(false);
                        window.set_duplicate_action_enabled(false);
                        window.set_duplicate_action_label("Move extra copies to system Trash".into());
                        window.set_activity_summary(format!("Running exact duplicate review for {} indexed items…", saved.len()).into());
                        window.set_status_message("Hashing the library in parallel… originals remain untouched.".into());
                    }
                    let weak_dupes = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = find_duplicate_groups(&saved);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_dupes.upgrade() {
                                match result {
                                    Ok(groups) => {
                                        let reclaimable = groups.iter().map(|group| group.reclaimable_bytes).sum::<u64>();
                                        let summary = if groups.is_empty() {
                                            format!("{} indexed files checked. No exact duplicate groups were found.", saved.len())
                                        } else {
                                            format!("{} exact duplicate groups · {} potentially reclaimable. Select all to keep one copy per group and send extras to system Trash.", groups.len(), format_bytes(reclaimable))
                                        };
                                        if let Ok(mut current) = groups_store.lock() {
                                            *current = groups.clone();
                                        }
                                        let rows = duplicate_group_rows(&groups, "");
                                        window.set_duplicate_groups(slint::ModelRc::from(rows.as_slice()));
                                        window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                                        window.set_activity_summary(summary.into());
                                        window.set_status_message("Exact duplicate scan complete. Select a group or select all groups to send extra copies to system Trash.".into());
                                    }
                                    Err(error) => {
                                        window.set_activity_summary(format!("Duplicate scan failed: {error}").into());
                                        window.set_status_message(format!("Duplicate scan failed: {error}").into());
                                    }
                                }
                            }
                        });
                    });
                }
                "duplicate-select-all" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let groups = duplicate_groups.lock().map(|saved| saved.clone()).unwrap_or_default();
                    if groups.is_empty() {
                        window.set_duplicate_all_selected(false);
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("Run an exact duplicate scan first. No groups are available.".into());
                        return;
                    }
                    let select_all = !window.get_duplicate_all_selected();
                    window.set_duplicate_all_selected(select_all);
                    window.set_selected_duplicate_group_id("".into());
                    window.set_selected_duplicate_keep_id("".into());
                    window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                    window.set_duplicate_action_enabled(select_all);
                    window.set_duplicate_action_label(if select_all {
                        format!("Move all extra copies to system Trash · {} groups", groups.len()).into()
                    } else {
                        "Move extra copies to system Trash".into()
                    });
                    window.set_status_message(if select_all {
                        format!("All {} groups selected. One copy per group will be kept automatically; every other exact match will go to system Trash.", groups.len()).into()
                    } else {
                        "Select all cleared. Choose one group to set a specific keeper.".into()
                    });
                }
                "duplicate-select-group" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    window.set_duplicate_all_selected(false);
                    window.set_duplicate_action_label("Move extra copies to system Trash".into());
                    let group_id = window.get_selected_duplicate_group_id().to_string();
                    let groups = duplicate_groups.lock().map(|saved| saved.clone()).unwrap_or_default();
                    let Some(group) = groups.iter().find(|group| group.sha256 == group_id) else {
                        window.set_status_message("That duplicate group is no longer available. Run the scan again.".into());
                        return;
                    };
                    let group_rows = duplicate_group_rows(&groups, &group_id);
                    let member_rows = duplicate_member_rows(group, "");
                    window.set_duplicate_groups(slint::ModelRc::from(group_rows.as_slice()));
                    window.set_duplicate_members(slint::ModelRc::from(member_rows.as_slice()));
                    window.set_selected_duplicate_keep_id("".into());
                    window.set_duplicate_all_selected(false);
                    window.set_duplicate_action_enabled(false);
                    window.set_status_message(format!("Choose which copy of this {}-file group to keep.", group.media.len()).into());
                }
                "duplicate-select-keep" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    window.set_duplicate_all_selected(false);
                    let group_id = window.get_selected_duplicate_group_id().to_string();
                    let keep_id = window.get_selected_duplicate_keep_id().to_string();
                    let groups = duplicate_groups.lock().map(|saved| saved.clone()).unwrap_or_default();
                    let Some(group) = groups.iter().find(|group| group.sha256 == group_id) else {
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("That duplicate group is no longer available. Run the scan again.".into());
                        return;
                    };
                    if !group.media.iter().any(|member| member.media_store_id == keep_id) {
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("Choose one of the listed copies to keep.".into());
                        return;
                    }
                    let member_rows = duplicate_member_rows(group, &keep_id);
                    window.set_duplicate_members(slint::ModelRc::from(member_rows.as_slice()));
                    window.set_duplicate_action_enabled(group.media.len() > 1);
                    window.set_status_message("KEEP selected. The other exact matches will be sent to system Trash.".into());
                }
                "duplicate-apply" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let all_selected = window.get_duplicate_all_selected();
                    let all_groups = duplicate_groups.lock().map(|saved| saved.clone()).unwrap_or_default();
                    let groups_to_process: Vec<DuplicateGroup> = if all_selected {
                        all_groups
                    } else {
                        let group_id = window.get_selected_duplicate_group_id().to_string();
                        let keep_id = window.get_selected_duplicate_keep_id().to_string();
                        let Some(group) = all_groups.into_iter().find(|group| group.sha256 == group_id) else {
                            window.set_duplicate_action_enabled(false);
                            window.set_status_message("That duplicate group is no longer available. Run the scan again.".into());
                            return;
                        };
                        if !group.media.iter().any(|member| member.media_store_id == keep_id) {
                            window.set_duplicate_action_enabled(false);
                            window.set_status_message("Choose which copy to keep before moving duplicates.".into());
                            return;
                        }
                        vec![group]
                    };
                    if groups_to_process.is_empty() {
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("No duplicate groups are available to move.".into());
                        return;
                    }
                    let selected_root = root.lock().ok().and_then(|value| value.clone());
                    let Some(selected_root) = selected_root else {
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("Choose a library folder again before moving duplicates.".into());
                        return;
                    };
                    let keep_id = window.get_selected_duplicate_keep_id().to_string();
                    let preferred_keep_ids = if all_selected {
                        std::collections::HashSet::new()
                    } else {
                        std::collections::HashSet::from([keep_id])
                    };
                    window.set_duplicate_action_enabled(false);
                    window.set_status_message("Verifying exact matches before sending extra copies to system Trash…".into());
                    let weak_move = weak_window.clone();
                    let groups_store = Arc::clone(&duplicate_groups);
                    let items_store = Arc::clone(&items);
                    std::thread::spawn(move || {
                        let result = move_duplicates_to_trash(&selected_root, &groups_to_process, &preferred_keep_ids);
                        let refreshed = scan_library(&selected_root).ok();
                        if let Some(scanned) = refreshed.as_ref()
                            && let Ok(mut current) = items_store.lock()
                        {
                            *current = scanned.clone();
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_move.upgrade() {
                                if let Ok(mut current) = groups_store.lock() { current.clear(); }
                                window.set_duplicate_groups(slint::ModelRc::from(Vec::<DuplicateGroupRow>::new().as_slice()));
                                window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                                window.set_selected_duplicate_group_id("".into());
                                window.set_selected_duplicate_keep_id("".into());
                                window.set_duplicate_all_selected(false);
                                window.set_duplicate_action_enabled(false);
                                window.set_duplicate_action_label("Move extra copies to system Trash".into());
                                match result {
                                    Ok((moved, skipped)) => {
                                        let summary = if skipped.is_empty() {
                                            format!("Moved {moved} exact duplicate copies to system Trash. One KEEP copy remains in each group.",)
                                        } else {
                                            format!("Moved {moved} copies to Trash · {} NOT MOVED: {}. Those originals remain in place.", skipped.len(), skipped.iter().take(3).cloned().collect::<Vec<_>>().join("; "))
                                        };
                                        window.set_activity_summary(summary.clone().into());
                                        window.set_status_message(summary.into());
                                    }
                                    Err(error) => {
                                        window.set_activity_summary(format!("Duplicate cleanup failed: {error}").into());
                                        window.set_status_message(format!("Duplicate cleanup failed: {error}").into());
                                    }
                                }
                                if let Some(scanned) = refreshed.as_ref() {
                                    let tab = window.get_active_tab().to_string();
                                    let query = window.get_search_query().to_string();
                                    let rows = rows_for(scanned, &tab, &query);
                                    window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                                }
                            }
                        });
                    });
                }
                "video-duplicates" => {
                    const VIDEO_SCAN_LIMIT: usize = 1_000;
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    let videos: Vec<DesktopItem> = saved.iter()
                        .filter(|item| item.kind == DesktopKind::Video)
                        .take(VIDEO_SCAN_LIMIT)
                        .cloned()
                        .collect();
                    let total_videos = saved.iter().filter(|item| item.kind == DesktopKind::Video).count();
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message(format!(
                            "Decoding five frames from up to {} videos with local FFmpeg…",
                            videos.len()
                        ).into());
                        window.set_activity_summary("Video samples are decoded locally. Similarity matches are review-only; no file can be sent to Trash from this report.".into());
                    }
                    let weak_video = weak_window.clone();
                    std::thread::spawn(move || {
                        let mut fingerprints = Vec::with_capacity(videos.len());
                        let mut skipped = 0usize;
                        let mut first_error = None;
                        for (index, item) in videos.iter().enumerate() {
                            match crate::video::decoder::fingerprint_video_path(&item.path) {
                                Ok(fingerprint) => fingerprints.push(fingerprint),
                                Err(error) => {
                                    skipped += 1;
                                    if first_error.is_none() {
                                        first_error = Some(format!("{}: {error}", item.name));
                                    }
                                    if error.contains("Install FFmpeg") || error.contains("Install FFmpeg (including ffprobe)") {
                                        break;
                                    }
                                }
                            }
                            if (index + 1) % 10 == 0 || index + 1 == videos.len() {
                                let done = index + 1;
                                let total = videos.len();
                                let weak_progress = weak_video.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(window) = weak_progress.upgrade() {
                                        window.set_status_message(format!(
                                            "Decoded {done} of {total} videos · five local frame samples per file"
                                        ).into());
                                    }
                                });
                            }
                        }

                        let report = crate::dedup::scan(
                            &fingerprints,
                            crate::dedup::DEFAULT_REVIEW_THRESHOLD,
                        );
                        let labels: std::collections::HashMap<String, String> = videos.iter()
                            .map(|item| (item.path.to_string_lossy().into_owned(), item.name.clone()))
                            .collect();
                        let mut lines = vec![
                            format!("Video frame review · {} decoded · {} skipped", fingerprints.len(), skipped),
                            "Five presentation-time frames per video · dHash + pHash · local FFmpeg decoding. Similarity candidates are suggestions; no files were changed or deleted.".into(),
                        ];
                        if total_videos > VIDEO_SCAN_LIMIT {
                            lines.push(format!(
                                "This scan is capped at {VIDEO_SCAN_LIMIT} videos. {} more videos were not scanned.",
                                total_videos - VIDEO_SCAN_LIMIT
                            ));
                        }
                        if report.exact_duplicate_pairs > 0 {
                            lines.push(format!(
                                "{} byte-identical video pairs were also found. Use Find duplicate files to manage exact copies.",
                                report.exact_duplicate_pairs
                            ));
                        }
                        let mut group_count = 0usize;
                        for cluster in &report.clusters {
                            let pairs: Vec<_> = cluster.pairs.iter()
                                .filter(|pair| !pair.evidence.exact_blake3_match)
                                .collect();
                            if pairs.is_empty() { continue; }
                            group_count += 1;
                            let pair = pairs[0];
                            let left = labels.get(&pair.left).map(String::as_str).unwrap_or(&pair.left);
                            let right = labels.get(&pair.right).map(String::as_str).unwrap_or(&pair.right);
                            lines.push(format!(
                                "{}. Similar video candidates · {:.0}% · {} ↔ {} · {}",
                                group_count, pair.score * 100.0, left, right, pair.reason
                            ));
                            for additional in pairs.iter().skip(1).take(3) {
                                let left = labels.get(&additional.left).map(String::as_str).unwrap_or(&additional.left);
                                let right = labels.get(&additional.right).map(String::as_str).unwrap_or(&additional.right);
                                lines.push(format!(
                                    "   {:.0}% · {} ↔ {}",
                                    additional.score * 100.0, left, right
                                ));
                            }
                        }
                        if group_count == 0 && first_error.is_none() {
                            lines.push("No visually similar video groups met the review threshold. Originals are untouched.".into());
                        }
                        if let Some(error) = first_error {
                            lines.push(format!("Example skipped item: {error}"));
                        }
                        let summary = lines.join("\n");
                        let decoded = fingerprints.len();
                        let total = total_videos;
                        let weak_done = weak_video.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_done.upgrade() {
                                window.set_activity_summary(summary.into());
                                window.set_status_message(format!(
                                    "Video frame review complete · {decoded}/{total} available · {skipped} skipped · {group_count} review groups · originals untouched."
                                ).into());
                            }
                        });
                    });
                }
                "visual-duplicates" => {
                    let saved = items.lock().map(|items| items.clone()).unwrap_or_default();
                    let paths: Vec<PathBuf> = saved.iter()
                        .filter(|item| item.kind == DesktopKind::Photo)
                        .map(|item| item.path.clone())
                        .collect();
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message(format!(
                            "Running offline AI photo similarity on up to {} images…",
                            paths.len().min(5_000)
                        ).into());
                    }
                    let weak_visual = weak_window.clone();
                    std::thread::spawn(move || {
                        let result = crate::visual_duplicates::scan_paths_with_ai(&paths, 5_000);
                        let result = result.map(|report| {
                            let mut lines = vec![
                                format!(
                                    "Offline visual review · {} photos analysed · {} skipped",
                                    report.scanned, report.skipped
                                ),
                                "dHash + pHash + on-device AI features. Review candidates only; no files were changed or deleted.".into(),
                            ];
                            if report.limit_reached {
                                lines.push("The scan limit is 5,000 photos. Run another scan on a smaller folder for the rest.".into());
                            }
                            for (index, group) in report.groups.iter().take(30).enumerate() {
                                let names = group.members.iter().take(4)
                                    .map(|member| member.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                let methods = group.matched_by.join(" + ");
                                let ai = group.best_ai_similarity
                                    .map(|score| format!(" · AI match {:.0}%", score * 100.0))
                                    .unwrap_or_default();
                                lines.push(format!(
                                    "{}. {} similar photos · {} · {}{}",
                                    index + 1, group.members.len(), methods, names, ai
                                ));
                            }
                            if report.groups.is_empty() {
                                lines.push("No visually similar groups were found. Originals are untouched.".into());
                            }
                            (lines.join("\n"), report.groups.len(), report.scanned, report.skipped)
                        });
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_visual.upgrade() {
                                match result {
                                    Ok((summary, group_count, scanned, skipped)) => {
                                        window.set_activity_summary(summary.into());
                                        window.set_status_message(format!(
                                            "Offline visual review finished · {scanned} analysed · {skipped} skipped · {group_count} candidate groups · originals untouched."
                                        ).into());
                                    }
                                    Err(error) => {
                                        window.set_activity_summary(format!("Visual review could not run: {error}").into());
                                        window.set_status_message("Offline visual review stopped. No files were changed.".into());
                                    }
                                }
                            }
                        });
                    });
                }
                "monitor-toggle" => {
                    let active = monitor.lock().ok().is_some_and(|slot| slot.is_some());
                    if active {
                        if let Ok(mut slot) = monitor.lock() { slot.take(); }
                        if let Ok(mut saved_settings) = settings.lock() {
                            saved_settings.monitor_enabled = false;
                            let _ = saved_settings.save(&settings_path);
                        }
                        if let Some(window) = weak_window.upgrade() {
                            window.set_monitor_summary("Automatic folder monitoring is off.".into());
                            window.set_status_message("Folder monitoring stopped.".into());
                        }
                    } else {
                        let selected_root = root.lock().ok().and_then(|value| value.clone());
                        let Some(folder) = selected_root else {
                            if let Some(window) = weak_window.upgrade() {
                                window.set_status_message("Choose a library folder before enabling automatic monitoring.".into());
                            }
                            return;
                        };
                        let snapshot = settings.lock().map(|value| value.clone()).unwrap_or_default();
                        match start_folder_monitor(
                            folder.clone(),
                            weak_window.clone(),
                            Duration::from_secs(snapshot.monitor_interval_seconds),
                            snapshot.remove_content_credentials,
                            snapshot.notifications_enabled,
                        ) {
                            Ok(handle) => {
                                if let Ok(mut slot) = monitor.lock() { *slot = Some(handle); }
                                if let Ok(mut saved_settings) = settings.lock() {
                                    saved_settings.monitor_enabled = true;
                                    let _ = saved_settings.save(&settings_path);
                                }
                                if let Some(window) = weak_window.upgrade() {
                                    window.set_monitor_summary(format!(
                                        "Monitoring {} every {} seconds. Existing files are not processed.",
                                        folder.display(), snapshot.monitor_interval_seconds
                                    ).into());
                                    window.set_status_message("Automatic folder monitoring enabled. New files are written to separate verified copies.".into());
                                }
                            }
                            Err(error) => if let Some(window) = weak_window.upgrade() {
                                window.set_monitor_summary("Automatic folder monitoring could not start.".into());
                                window.set_status_message(error.into());
                            },
                        }
                    }
                }
                "LAN" => {
                    let existing = host.lock().ok().and_then(|mut host| host.take());
                    if let Some(existing) = existing {
                        existing.stop();
                        if let Some(window) = weak_window.upgrade() {
                            let empty_links: Vec<LanLink> = Vec::new();
                            window.set_lan_links(slint::ModelRc::from(empty_links.as_slice()));
                            window.set_lan_running(false);
                            window.set_lan_summary("Hosting stopped. All temporary upload links have been revoked.".into());
                            window.set_status_message("Private LAN host stopped.".into());
                        }
                    } else {
                        match start_host() {
                            Ok(started) => {
                                let urls = started.urls().to_vec();
                                if let Ok(mut host_slot) = host.lock() {
                                    *host_slot = Some(started);
                                }
                                if let Some(window) = weak_window.upgrade() {
                                    let links: Vec<LanLink> = urls.iter()
                                        .map(|url| LanLink {
                                            label: crate::lan::display_address(url).into(),
                                            url: url.as_str().into(),
                                        })
                                        .collect();
                                    window.set_lan_links(slint::ModelRc::from(links.as_slice()));
                                    window.set_lan_running(true);
                                    window.set_lan_summary(format!(
                                        "{} private-network upload address(es) are available. Open a link here or copy it to share with a trusted device.",
                                        urls.len()
                                    ).into());
                                    window.set_status_message("Private LAN host started · temporary token-protected links are ready.".into());
                                }
                            }
                            Err(error) => if let Some(window) = weak_window.upgrade() {
                                window.set_lan_summary(format!("Could not start LAN hosting: {error}").into());
                                window.set_status_message("LAN host did not start.".into());
                            },
                        }
                    }
                }
                "open-lan-link" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let url = window.get_selected_lan_link().to_string();
                    match open_external_url(&url) {
                        Ok(()) => window.set_status_message("Opening the private upload page in your default browser…".into()),
                        Err(error) => window.set_status_message(error.into()),
                    }
                }
                "copy-lan-link" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let url = window.get_selected_lan_link().to_string();
                    match copy_text_to_clipboard(&url) {
                        Ok(()) => window.set_status_message("Private upload link copied to the clipboard.".into()),
                        Err(error) => window.set_status_message(error.into()),
                    }
                }
                "toggle-notifications" => {
                    let Some(window) = weak_window.upgrade() else { return; };
                    let enabled = window.get_notifications_enabled();
                    if let Ok(mut saved_settings) = settings.lock() {
                        saved_settings.notifications_enabled = enabled;
                        if let Err(error) = saved_settings.save(&settings_path) {
                            window.set_status_message(format!("Could not save notification preference: {error}").into());
                            return;
                        }
                    }
                    if enabled {
                        let _ = crate::notifications::send("MetaClean notifications enabled", "You will be notified when a supported clean operation finishes.");
                        window.set_status_message("Desktop completion notifications enabled.".into());
                    } else {
                        window.set_status_message("Desktop completion notifications disabled.".into());
                    }
                }
                "Settings" => {
                    if let Some(window) = weak_window.upgrade() {
                        window.set_inspection_summary(format!(
                            "Parallel worker limit: {}\nRewrite limit per file: {}\nDesktop notifications: {}\nFolder monitoring: {}\nC2PA removal: {}\nPrivacy: files remain on this computer unless you explicitly start the private LAN host.",
                            worker_count(),
                            format_bytes(crate::processing::max_rewrite_bytes()),
                            if settings.lock().map(|value| value.notifications_enabled).unwrap_or(true) { "on" } else { "off" },
                            if settings.lock().map(|value| value.monitor_enabled).unwrap_or(false) { "on" } else { "off" },
                            if settings.lock().map(|value| value.remove_content_credentials).unwrap_or(false) { "on" } else { "off" }
                        ).into());
                        window.set_status_message("Settings are local. Advanced limits use environment variables.".into());
                    }
                }
                _ => {}
            }
        }
    });

    let initial_snapshot = settings.lock().map(|value| value.clone()).unwrap_or_default();
    if let Some(folder) = root.lock().ok().and_then(|value| value.clone()) {
        if folder.is_dir() {
            spawn_scan(folder.clone(), Arc::clone(&items), weak.clone(), "Photos".into(), String::new());
            if initial_snapshot.monitor_enabled {
                match start_folder_monitor(
                    folder.clone(),
                    weak.clone(),
                    Duration::from_secs(initial_snapshot.monitor_interval_seconds),
                    initial_snapshot.remove_content_credentials,
                    initial_snapshot.notifications_enabled,
                ) {
                    Ok(handle) => {
                        if let Ok(mut slot) = monitor.lock() { *slot = Some(handle); }
                    }
                    Err(error) => {
                        if let Ok(mut saved_settings) = settings.lock() {
                            saved_settings.monitor_enabled = false;
                            let _ = saved_settings.save(&settings_path);
                        }
                        window.set_monitor_summary("Saved monitoring preference could not resume.".into());
                        window.set_status_message(format!("Folder monitoring was not resumed: {error}").into());
                    }
                }
            }
        } else if initial_snapshot.monitor_enabled {
            if let Ok(mut saved_settings) = settings.lock() {
                saved_settings.monitor_enabled = false;
                let _ = saved_settings.save(&settings_path);
            }
            window.set_monitor_summary("Saved library folder is no longer available. Monitoring is off.".into());
        }
    }

    window.run()?;
    if let Ok(mut host_slot) = host.lock()
        && let Some(host) = host_slot.take()
    {
        host.stop();
    }
    if let Ok(mut monitor_slot) = monitor.lock() {
        monitor_slot.take();
    }
    Ok(())
}

#[cfg(test)]
mod duplicate_trash_tests {
    use super::*;
    use crate::hash::{hex_digest, sha256_reader};

    fn duplicate_group(root: &Path, first_name: &str, second_name: &str, bytes: &[u8]) -> DuplicateGroup {
        let first = root.join(first_name);
        let second = root.join(second_name);
        fs::write(&first, bytes).unwrap();
        fs::write(&second, bytes).unwrap();
        let digest = sha256_reader(bytes).unwrap();
        let hash = hex_digest(&digest.sha256);
        DuplicateGroup {
            sha256: hash.clone(),
            size_bytes: digest.bytes_read,
            media: vec![
                HashedMedia {
                    media_store_id: first.display().to_string(),
                    display_name: first_name.into(),
                    size_bytes: digest.bytes_read,
                    sha256: hash.clone(),
                },
                HashedMedia {
                    media_store_id: second.display().to_string(),
                    display_name: second_name.into(),
                    size_bytes: digest.bytes_read,
                    sha256: hash,
                },
            ],
            reclaimable_bytes: digest.bytes_read,
        }
    }

    #[test]
    fn select_all_keeps_one_copy_and_sends_only_the_extra_to_trash() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Pictures");
        let trash = temp.path().join("Trash");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&trash).unwrap();
        let bytes = b"identical media payload";
        let group = duplicate_group(&root, "camera.jpg", "messenger-copy.jpg", bytes);

        let (moved, skipped) = move_duplicates_to_trash_with(
            &root,
            &[group],
            &std::collections::HashSet::new(),
            |source| {
                let destination = trash.join(source.file_name().unwrap());
                fs::rename(source, destination).map_err(|error| error.to_string())
            },
        ).unwrap();

        assert_eq!(moved, 1);
        assert!(skipped.is_empty());
        assert!(root.join("camera.jpg").exists(), "the deterministic first copy must remain");
        assert!(!root.join("messenger-copy.jpg").exists());
        assert_eq!(fs::read(trash.join("messenger-copy.jpg")).unwrap(), bytes);
    }

    #[test]
    fn manually_selected_keeper_is_respected_and_changed_extras_are_never_trashed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Pictures");
        let trash = temp.path().join("Trash");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&trash).unwrap();
        let group = duplicate_group(&root, "a.jpg", "b.jpg", b"original bytes");
        let preferred = std::collections::HashSet::from([root.join("b.jpg").display().to_string()]);

        let (moved, skipped) = move_duplicates_to_trash_with(
            &root,
            &[group],
            &preferred,
            |source| {
                let destination = trash.join(source.file_name().unwrap());
                fs::rename(source, destination).map_err(|error| error.to_string())
            },
        ).unwrap();

        assert_eq!(moved, 1);
        assert!(skipped.is_empty());
        assert!(root.join("b.jpg").exists(), "the manually selected keeper must remain");
        assert!(!root.join("a.jpg").exists());
    }

    #[test]
    fn changed_extra_is_skipped_and_the_original_is_left_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Pictures");
        fs::create_dir_all(&root).unwrap();
        let keeper = root.join("keeper.jpg");
        let extra = root.join("extra.jpg");
        let original = b"original bytes";
        fs::write(&keeper, original).unwrap();
        fs::write(&extra, b"changed after scan").unwrap();
        let digest = sha256_reader(&original[..]).unwrap();
        let hash = hex_digest(&digest.sha256);
        let group = DuplicateGroup {
            sha256: hash.clone(),
            size_bytes: digest.bytes_read,
            media: vec![
                HashedMedia { media_store_id: keeper.display().to_string(), display_name: "keeper.jpg".into(), size_bytes: digest.bytes_read, sha256: hash.clone() },
                HashedMedia { media_store_id: extra.display().to_string(), display_name: "extra.jpg".into(), size_bytes: digest.bytes_read, sha256: hash },
            ],
            reclaimable_bytes: digest.bytes_read,
        };
        let (moved, skipped) = move_duplicates_to_trash_with(
            &root,
            &[group],
            &std::collections::HashSet::new(),
            |_source| panic!("a changed extra must never reach the Trash provider"),
        ).unwrap();
        assert_eq!(moved, 0);
        assert_eq!(skipped.len(), 1);
        assert!(keeper.exists());
        assert_eq!(fs::read(extra).unwrap(), b"changed after scan");
    }

    #[test]
    fn old_review_folder_copy_is_not_preferred_over_library_copy() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Pictures");
        let review = root.join("MetaClean Duplicate Review");
        fs::create_dir_all(&review).unwrap();
        let normal = root.join("camera.jpg");
        let old_review = review.join("camera.jpg");
        let bytes = b"identical media payload";
        fs::write(&normal, bytes).unwrap();
        fs::write(&old_review, bytes).unwrap();
        let digest = sha256_reader(&bytes[..]).unwrap();
        let hash = hex_digest(&digest.sha256);
        let group = DuplicateGroup {
            sha256: hash.clone(),
            size_bytes: digest.bytes_read,
            media: vec![
                HashedMedia {
                    media_store_id: old_review.display().to_string(),
                    display_name: "camera.jpg".into(),
                    size_bytes: digest.bytes_read,
                    sha256: hash.clone(),
                },
                HashedMedia {
                    media_store_id: normal.display().to_string(),
                    display_name: "camera.jpg".into(),
                    size_bytes: digest.bytes_read,
                    sha256: hash,
                },
            ],
            reclaimable_bytes: digest.bytes_read,
        };
        let trash = temp.path().join("Trash");
        fs::create_dir_all(&trash).unwrap();
        let (moved, skipped) = move_duplicates_to_trash_with(
            &root,
            &[group],
            &std::collections::HashSet::new(),
            |source| {
                let destination = trash.join("old-review-copy.jpg");
                fs::rename(source, destination).map_err(|error| error.to_string())
            },
        ).unwrap();
        assert_eq!(moved, 1);
        assert!(skipped.is_empty());
        assert!(normal.exists(), "the copy in the selected library should remain");
        assert!(!old_review.exists(), "the old review-folder copy should be trashed");
    }

    #[test]
    fn duplicate_scan_fails_closed_when_any_file_cannot_be_opened() {
        let missing = PathBuf::from("/this/path/does/not/exist/MetaClean-check.jpg");
        let item = DesktopItem {
            path: missing,
            name: "MetaClean-check.jpg".into(),
            extension: "jpg".into(),
            size_bytes: 1,
            modified_epoch_seconds: 0,
            kind: DesktopKind::Photo,
        };
        let error = find_duplicate_groups(&[item]).unwrap_err();
        assert!(error.contains("could not open for duplicate verification"));
    }

    #[test]
    fn changed_keeper_blocks_the_whole_group() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Pictures");
        fs::create_dir_all(&root).unwrap();
        let group = duplicate_group(&root, "a.jpg", "b.jpg", b"same bytes");
        fs::write(root.join("a.jpg"), b"keeper changed").unwrap();
        let (moved, skipped) = move_duplicates_to_trash_with(
            &root,
            &[group],
            &std::collections::HashSet::new(),
            |_source| panic!("no extra can be moved without a valid keeper"),
        ).unwrap();
        assert_eq!(moved, 0);
        assert_eq!(skipped.len(), 1);
        assert!(root.join("b.jpg").exists());
    }
}
