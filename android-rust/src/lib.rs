pub mod ai_metadata;
#[cfg(target_os = "android")]
pub mod android_bridge;
pub mod clean;
pub mod containers;
pub mod duplicates;
pub mod dedup;
pub mod hash;
pub mod media;
pub mod media_engine;
pub mod video;
pub mod metadata;
pub mod receipt;
pub mod settings;
pub mod processing;
pub mod preview;
pub mod identity;
pub mod library;
pub mod visual_duplicates;
#[cfg(feature = "desktop")]
pub mod desktop;
#[cfg(feature = "desktop")]
pub mod monitor;
#[cfg(feature = "desktop")]
pub mod notifications;
#[cfg(feature = "lan")]
pub mod lan;

#[cfg(target_os = "android")]
use std::collections::{HashMap, HashSet};
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicU64, Ordering};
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
    if let Some(data_path) = bridge_app.internal_data_path() {
        let profile_directory = data_path.join("MetaClean").join("profiles");
        if let Err(error) = identity::set_profile_store_directory(profile_directory) {
            log_android_startup_error(&format!("Could not prepare private identity profile storage: {error}"));
        }
    }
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

    let settings_path = bridge_app.internal_data_path()
        .map(|path| path.join("MetaClean").join("settings.json"));
    let settings: Arc<Mutex<settings::AppSettings>> = Arc::new(Mutex::new(
        settings_path.as_ref()
            .map(|path| settings::AppSettings::load_or_default(path))
            .unwrap_or_default()
    ));
    let items: Arc<Mutex<Vec<MediaItem>>> = Arc::new(Mutex::new(Vec::new()));
    let duplicate_groups: Arc<Mutex<Vec<duplicates::DuplicateGroup>>> = Arc::new(Mutex::new(Vec::new()));
    let selected_ids: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let thumbnail_cache: Arc<Mutex<HashMap<String, crate::preview::Thumbnail>>> = Arc::new(Mutex::new(HashMap::new()));
    let preview_revision = Arc::new(AtomicU64::new(0));
    let saved_profile: Arc<Mutex<Option<identity::IdentityProfile>>> = Arc::new(Mutex::new(None));
    #[cfg(feature = "lan")]
    let lan_host: Arc<Mutex<Option<lan::HostHandle>>> = Arc::new(Mutex::new(None));
    refresh_android_profile_names(&window);
    window.set_source_action_label("Photo & video access".into());
    window.set_rewrite_limit_label(format_bytes(processing::max_rewrite_bytes()).into());
    window.set_activity_summary("No completed operations yet. Select media to inspect or clean it, or run an exact duplicate scan.".into());
    if let Ok(saved_settings) = settings.lock() {
        window.set_remove_content_credentials(saved_settings.remove_content_credentials);
        window.set_notifications_enabled(saved_settings.notifications_enabled);
    }
    #[cfg(feature = "lan")]
    {
        window.set_lan_available(true);
        window.set_lan_summary("Hosting is off. Start the host to create temporary upload links for trusted devices on this private network.".into());
    }
    #[cfg(not(feature = "lan"))]
    {
        window.set_lan_available(false);
        window.set_lan_summary("Private LAN hosting is not included in this Android build.".into());
    }
    let weak_window = window.as_weak();
    window.on_action({
        let items = Arc::clone(&items);
        let duplicate_groups = Arc::clone(&duplicate_groups);
        let saved_profile = Arc::clone(&saved_profile);
        let settings = Arc::clone(&settings);
        let settings_path = settings_path.clone();
        let selected_ids = Arc::clone(&selected_ids);
        let thumbnail_cache = Arc::clone(&thumbnail_cache);
        let preview_revision = Arc::clone(&preview_revision);
        #[cfg(feature = "lan")]
        let lan_host = Arc::clone(&lan_host);
        move |action| match action.as_str() {
            "grant-media-access" => {
                let has_photo_video_access = android_bridge::gallery_access(&bridge_app)
                    .map(|access| access.images || access.videos || access.selected_media)
                    .unwrap_or(false);
                if has_photo_video_access {
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message("Opening Android app permissions…".into());
                        window.set_gallery_summary("Change photo and video access in Android settings, then return and scan media again.".into());
                    }
                    android_bridge::open_app_permission_settings(bridge_app.clone());
                } else {
                    if let Some(window) = weak_window.upgrade() {
                        window.set_status_message("Requesting photo and video access…".into());
                        window.set_gallery_summary("Choose which photos and videos MetaClean can access. Return and scan media to refresh the gallery.".into());
                    }
                    android_bridge::request_gallery_permissions(bridge_app.clone());
                }
            }
            "manage-media-access" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_status_message("Opening Android app permissions…".into());
                    window.set_gallery_summary("Change photo and video access in Android settings, then return and scan media again.".into());
                }
                android_bridge::open_app_permission_settings(bridge_app.clone());
            }
            "scan" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_status_message("Scanning your accessible media…".into());
                    window.set_gallery_summary("Reading your media library. Your files stay on this device.".into());
                }
                let app_for_scan = bridge_app.clone();
                let items_for_scan = Arc::clone(&items);
                let selected_for_scan = Arc::clone(&selected_ids);
                let thumbnails_for_scan = Arc::clone(&thumbnail_cache);
                let revisions_for_scan = Arc::clone(&preview_revision);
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
                            if let Ok(mut saved) = items_for_scan.lock() { *saved = scanned.clone(); }
                            if let Ok(mut selected) = selected_for_scan.lock() { selected.clear(); }
                            if let Ok(mut cache) = thumbnails_for_scan.lock() { cache.clear(); }
                            revisions_for_scan.fetch_add(1, Ordering::Relaxed);
                            let photos = scanned.iter().filter(|item| is_photo(item.kind)).count();
                            let videos = scanned.iter().filter(|item| item.kind == MediaKind::Video).count();
                            let cleaned = scanned.iter().filter(|item| is_cleaned_android(item)).count();
                            let total = scanned.len();
                            let summary = if access.is_full() {
                                format!("Indexed {total} accessible items · browse in pages of 48.")
                            } else {
                                format!("Limited access: {total} permitted or selected items are visible.")
                            };
                            let scanned_for_ui = scanned.clone();
                            let cache_for_ui = Arc::clone(&thumbnails_for_scan);
                            let status = format!("Scan complete · {photos} photos · {videos} videos · loading previews");
                            let weak = weak_for_scan.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak.upgrade() {
                                    let cached = cache_for_ui.lock().map(|saved| saved.clone()).unwrap_or_default();
                                    let (rows, matches) = rows_for(
                                        &scanned_for_ui, "Photos", "", &HashSet::new(), &cached, 48
                                    );
                                    window.set_photo_count(photos.to_string().into());
                                    window.set_video_count(videos.to_string().into());
                                    window.set_clean_count(cleaned.to_string().into());
                                    window.set_gallery_summary(summary.into());
                                    window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                                    window.set_visible_media_limit(48);
                                    window.set_visible_media_count(rows.len() as i32);
                                    window.set_total_media_count(matches as i32);
                                    window.set_selection_summary("0 selected".into());
                                    window.set_active_tab("Photos".into());
                                    window.set_selected_media_id("".into());
                                    window.set_selected_media_name("".into());
                                    window.set_has_selection(false);
                                    window.set_show_identity_editor(false);
                                    window.set_can_delete_selected(false);
                                    window.set_can_clean_selected(false);
                                    window.set_can_edit_identity(false);
                                    window.set_status_message(status.into());
                                }
                            });
                            queue_android_gallery_previews(
                                app_for_scan.clone(), scanned, "Photos".into(), "".into(), 48,
                                selected_for_scan, thumbnails_for_scan, revisions_for_scan, weak_for_scan,
                            );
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
            "Photos" | "Videos" | "Audio" | "Gallery" | "search" => {
                let scanned = items.lock().map(|items| items.clone()).unwrap_or_default();
                let Some(window) = weak_window.upgrade() else { return; };
                let current_tab = window.get_active_tab().to_string();
                let tab = match action.as_str() {
                    "Videos" => "Videos".to_string(),
                    "Audio" => "Audio".to_string(),
                    "search" if matches!(current_tab.as_str(), "Photos" | "Videos" | "Audio") => current_tab,
                    _ => "Photos".to_string(),
                };
                let query = window.get_search_query().to_string();
                let limit = window.get_visible_media_limit().max(48) as usize;
                let selected = selected_ids.lock().map(|value| value.clone()).unwrap_or_default();
                let previews = thumbnail_cache.lock().map(|value| value.clone()).unwrap_or_default();
                let (rows, total) = rows_for(&scanned, &tab, &query, &selected, &previews, limit);
                window.set_active_tab(tab.clone().into());
                window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                window.set_visible_media_count(rows.len() as i32);
                window.set_total_media_count(total as i32);
                window.set_selection_summary(format!("{} selected", selected.len()).into());
                window.set_status_message(format!("Showing {} of {} {}", rows.len(), total, tab.to_ascii_lowercase()).into());
                queue_android_gallery_previews(
                    bridge_app.clone(), scanned, tab, query, limit,
                    Arc::clone(&selected_ids), Arc::clone(&thumbnail_cache),
                    Arc::clone(&preview_revision), weak_window.clone(),
                );
            }
            _ if action.as_str().starts_with("toggle-select:")
                || action.as_str() == "select-all-supported" || action.as_str() == "clear-selection" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let scanned = items.lock().map(|value| value.clone()).unwrap_or_default();
                let mut selected = selected_ids.lock().map(|value| value.clone()).unwrap_or_default();
                if let Some(id) = action.as_str().strip_prefix("toggle-select:") {
                    if selected.contains(id) {
                        selected.remove(id);
                    } else if scanned.iter().any(|item| item.media_store_id == id && can_clean_android(item)) {
                        selected.insert(id.to_string());
                    }
                } else if action.as_str() == "select-all-supported" {
                    selected = scanned.iter().filter(|item| can_clean_android(item))
                        .map(|item| item.media_store_id.clone()).collect();
                } else {
                    selected.clear();
                }
                if let Ok(mut saved) = selected_ids.lock() { *saved = selected.clone(); }
                let tab = window.get_active_tab().to_string();
                let query = window.get_search_query().to_string();
                let limit = window.get_visible_media_limit().max(48) as usize;
                let previews = thumbnail_cache.lock().map(|value| value.clone()).unwrap_or_default();
                let (rows, total) = rows_for(&scanned, &tab, &query, &selected, &previews, limit);
                window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                window.set_visible_media_count(rows.len() as i32);
                window.set_total_media_count(total as i32);
                window.set_selection_summary(format!("{} selected", selected.len()).into());
                window.set_status_message(if selected.is_empty() {
                    "Selection cleared. Originals remain unchanged.".into()
                } else {
                    format!("{} supported media items selected across the accessible library. Clean selected to create separate verified copies.", selected.len()).into()
                });
            }
            "load-more" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let scanned = items.lock().map(|value| value.clone()).unwrap_or_default();
                let limit = (window.get_visible_media_limit().max(48) + 48).min(50_000);
                window.set_visible_media_limit(limit);
                let tab = window.get_active_tab().to_string();
                let query = window.get_search_query().to_string();
                let selected = selected_ids.lock().map(|value| value.clone()).unwrap_or_default();
                let previews = thumbnail_cache.lock().map(|value| value.clone()).unwrap_or_default();
                let (rows, total) = rows_for(&scanned, &tab, &query, &selected, &previews, limit as usize);
                window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                window.set_visible_media_count(rows.len() as i32);
                window.set_total_media_count(total as i32);
                window.set_status_message(format!("Loading previews · {} of {} media items", rows.len(), total).into());
                queue_android_gallery_previews(
                    bridge_app.clone(), scanned, tab, query, limit as usize,
                    Arc::clone(&selected_ids), Arc::clone(&thumbnail_cache),
                    Arc::clone(&preview_revision), weak_window.clone(),
                );
            }

            "select-media" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let selected_id = window.get_selected_media_id().to_string();
                let selected_name = window.get_selected_media_name().to_string();
                window.set_has_selection(true);
                window.set_show_identity_editor(false);
                window.set_show_file_details(false);
                window.set_cleaning_style("Remove".into());
                window.set_status_message(format!("Checking {selected_name}…").into());
                window.set_inspection_summary("Checking which details are stored in this file…".into());
                window.set_file_details_summary("".into());
                window.set_can_delete_selected(false);
                window.set_can_clean_selected(false);
                window.set_can_edit_identity(false);

                let selected_item = items.lock().ok()
                    .and_then(|saved| saved.iter().find(|item| item.media_store_id == selected_id).cloned());

                let Some(selected_item) = selected_item else {
                    window.set_inspection_summary("This item is no longer in the current gallery index. Scan again.".into());
                    return;
                };
                window.set_can_delete_selected(android_bridge::supports_delete_requests(&bridge_app));
                let extension = selected_item.extension.as_deref().unwrap_or("").to_ascii_lowercase();
                window.set_can_clean_selected(can_clean_android(&selected_item));
                window.set_can_edit_identity(matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp"));

                let app_for_inspection = bridge_app.clone();
                let thumbnails_for_inspection = Arc::clone(&thumbnail_cache);
                let selected_item_for_cache = selected_item.clone();
                let weak_for_inspection = weak_window.clone();
                std::thread::spawn(move || {
                    let result = android_bridge::open_media_file(&app_for_inspection, &selected_item.content_uri)
                        .map_err(|error| format!("Could not open selected media: {error}"))
                        .and_then(|file| {
                            let preview_file = file.try_clone()
                                .map_err(|error| format!("Could not open the preview stream: {error}"))?;
                            let preview = crate::preview::from_file(preview_file).ok();
                            let digest_file = file.try_clone()
                                .map_err(|error| format!("Could not create a read-only hash stream: {error}"))?;
                            let digest = hash::sha256_reader(digest_file)
                                .map_err(|error| format!("Could not hash selected media: {error}"))?;
                            let report = metadata::inspect_file(&file)
                                .map_err(|error| format!("Metadata inspection unavailable: {error}"))?;
                            Ok((report, hash::hex_digest(&digest.sha256), digest.bytes_read, preview))
                        });

                    let weak = weak_for_inspection;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak.upgrade() {
                            match result {
                                Ok((report, sha256, bytes, preview)) => {
                                    let (summary, details) = format_inspection_summary(&report, &sha256, bytes);
                                    let status = "File checked. Choose what to do with its details.".to_string();
                                    window.set_inspection_summary(summary.into());
                                    window.set_file_details_summary(details.into());
                                    if let Some(thumbnail) = preview {
                                        if let Ok(mut cache) = thumbnails_for_inspection.lock() {
                                            cache.insert(selected_item_for_cache.media_store_id.clone(), thumbnail.clone());
                                        }
                                        let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                            &thumbnail.rgba, thumbnail.width, thumbnail.height
                                        );
                                        window.set_selected_preview(slint::Image::from_rgba8(pixels));
                                    }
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
            "toggle-notifications" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let enabled = window.get_notifications_enabled();
                if let Ok(mut saved_settings) = settings.lock() {
                    saved_settings.notifications_enabled = enabled;
                    if let Some(path) = settings_path.as_ref() {
                        if let Err(error) = saved_settings.save(path) {
                            window.set_status_message(format!("Could not save notification preference: {error}").into());
                            return;
                        }
                    }
                }
                if enabled {
                    android_bridge::request_notification_permission(bridge_app.clone());
                    window.set_status_message("Android completion notifications enabled. Allow the Android permission prompt to receive them.".into());
                } else {
                    window.set_status_message("Android completion notifications disabled.".into());
                }
            }
            "toggle-c2pa-removal" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let enabled = window.get_remove_content_credentials();
                if let Ok(mut saved_settings) = settings.lock() {
                    saved_settings.remove_content_credentials = enabled;
                    if let Some(path) = settings_path.as_ref() {
                        if let Err(error) = saved_settings.save(path) {
                            window.set_status_message(format!("Could not save the local privacy setting: {error}").into());
                            return;
                        }
                    }
                }
                window.set_status_message(if enabled {
                    "Proof-of-origin details will be removed from the new copy.".into()
                } else {
                    "Proof-of-origin details will be kept.".into()
                });
            }
            _ if action.as_str() == "clean-copy"
                || action.as_str() == "clean-selected"
                || action.as_str().starts_with("clean-item:") => {
                let Some(window) = weak_window.upgrade() else { return; };
                let scanned = items.lock().map(|saved| saved.clone()).unwrap_or_default();
                let is_batch = action.as_str() == "clean-selected";
                let requested_id = action.as_str().strip_prefix("clean-item:")
                    .map(str::to_string)
                    .unwrap_or_else(|| window.get_selected_media_id().to_string());
                let targets: Vec<MediaItem> = if is_batch {
                    let ids = selected_ids.lock().map(|saved| saved.clone()).unwrap_or_default();
                    scanned.iter().filter(|item| ids.contains(&item.media_store_id) && can_clean_android(item))
                        .cloned().collect()
                } else {
                    scanned.iter().find(|item| item.media_store_id == requested_id && can_clean_android(item))
                        .cloned().into_iter().collect()
                };
                if targets.is_empty() {
                    window.set_status_message("No supported non-empty media items are selected. Unsupported files are skipped.".into());
                    return;
                }
                if !is_batch && action.as_str() == "clean-copy" && !window.get_can_clean_selected() {
                    window.set_status_message("This format is currently inspection-only. The source was not changed.".into());
                    return;
                }
                let remove_c2pa = window.get_remove_content_credentials();
                if let Ok(mut saved_settings) = settings.lock() {
                    saved_settings.remove_content_credentials = remove_c2pa;
                    if let Some(path) = settings_path.as_ref() {
                        if let Err(error) = saved_settings.save(path) {
                            window.set_status_message(format!("Could not save the local privacy setting: {error}").into());
                            return;
                        }
                    }
                }
                if !is_batch {
                    window.set_selected_media_id(targets[0].media_store_id.clone().into());
                    window.set_selected_media_name(targets[0].display_name.clone().into());
                    window.set_has_selection(true);
                }
                let total = targets.len();
                window.set_activity_summary(format!("Preparing {total} media items. Each replacement is verified before Android asks to remove its original.").into());
                window.set_status_message(format!("Starting clean · 0/{total} complete").into());

                let app = bridge_app.clone();
                let items_after = Arc::clone(&items);
                let settings_after = Arc::clone(&settings);
                let selected_after = Arc::clone(&selected_ids);
                let thumbnails_after = Arc::clone(&thumbnail_cache);
                let revision_after = Arc::clone(&preview_revision);
                let weak = weak_window.clone();
                let tab_after = window.get_active_tab().to_string();
                let query_after = window.get_search_query().to_string();
                let limit_after = window.get_visible_media_limit().max(48) as usize;
                std::thread::spawn(move || {
                    let preferred_keep_ids: HashSet<String> = targets.iter()
                        .map(|item| item.media_store_id.clone())
                        .collect();
                    match android_duplicate_trash_preflight(&app, &preferred_keep_ids, None) {
                        Ok(count) if count > 0 => {
                            let weak_notice = weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak_notice.upgrade() {
                                    window.set_activity_summary(format!("{} exact duplicate copies were selected for Android Trash. Approve the system prompt, then run Clean again to finish cleaning the kept files.", count).into());
                                    window.set_status_message(format!("Android Trash approval opened for {count} extra copies. No cleaned copies were created yet.").into());
                                }
                            });
                            return;
                        }
                        Err(error) => {
                            let weak_notice = weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak_notice.upgrade() {
                                    window.set_activity_summary(format!("Clean paused: {error}. No cleaned copies were created.").into());
                                    window.set_status_message("Duplicate cleanup must finish before Clean can continue.".into());
                                }
                            });
                            return;
                        }
                        Ok(_) => {}
                    }

                    let latest_items = match android_bridge::scan_gallery(&app) {
                        Ok(latest) => latest,
                        Err(error) => {
                            let weak_notice = weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak_notice.upgrade() {
                                    window.set_status_message(format!("Could not refresh the gallery after duplicate cleanup: {error}. Run Gallery scan and retry.").into());
                                }
                            });
                            return;
                        }
                    };
                    let latest_ids: HashSet<String> = latest_items.iter()
                        .map(|item| item.media_store_id.clone())
                        .collect();
                    let targets: Vec<MediaItem> = targets.into_iter()
                        .filter(|item| latest_ids.contains(&item.media_store_id))
                        .collect();
                    if targets.is_empty() {
                        let weak_notice = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_notice.upgrade() {
                                window.set_status_message("No selected copies remain after duplicate cleanup. Select the kept copy and run Clean again.".into());
                            }
                        });
                        return;
                    }

                    // Reuse the same bundled MobileNetV3 on-device model used
                    // by Visual Duplicate Review. It only flags visually similar
                    // selected photos; it never authorizes a deletion.
                    let ai_sources = targets.iter()
                        .filter(|item| is_photo(item.kind))
                        .map(|item| crate::visual_duplicates::VisualSource {
                            id: item.content_uri.clone(),
                            name: item.display_name.clone(),
                            path: std::path::PathBuf::from(&item.content_uri),
                            size_bytes: item.size_bytes,
                        })
                        .collect::<Vec<_>>();
                    let ai_visual_groups = if ai_sources.len() >= 2 {
                        match crate::visual_duplicates::scan_sources_with_ai(
                            &ai_sources,
                            ai_sources.len().min(1_000),
                            |source| android_bridge::open_media_file(&app, &source.id)
                                .map(std::io::BufReader::new),
                        ) {
                            Ok(report) => report.groups.len(),
                            Err(error) => {
                                eprintln!("MetaClean on-device visual preflight was unavailable: {error}");
                                0
                            }
                        }
                    } else {
                        0
                    };

                    let mut success_count = 0usize;
                    let mut kept_count = 0usize;
                    let mut failed = Vec::new();
                    let mut failed_media_ids = HashSet::<String>::new();
                    let mut replacement_originals = Vec::<String>::new();
                    let mut removed_total = 0usize;
                    let mut bytes_total = 0u64;
                    let total = targets.len();
                    for (index, item) in targets.iter().enumerate() {
                        let weak_progress = weak.clone();
                        let progress = format!("Cleaning {} of {} · {}", index + 1, total, item.display_name);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak_progress.upgrade() {
                                window.set_status_message(progress.into());
                            }
                        });
                        match android_bridge::export_clean_copy(&app, &item.content_uri, &item.display_name, remove_c2pa) {
                            Ok((uri, _removed, bytes)) if uri == item.content_uri => {
                                kept_count += 1;
                                bytes_total = bytes_total.saturating_add(bytes);
                            }
                            Ok((_uri, removed, bytes)) => {
                                success_count += 1;
                                replacement_originals.push(item.content_uri.clone());
                                removed_total += removed;
                                bytes_total = bytes_total.saturating_add(bytes);
                            }
                            Err(error) => {
                                failed_media_ids.insert(item.media_store_id.clone());
                                failed.push(format!("{}: {}", item.display_name, error.lines().next().unwrap_or("Unknown error")));
                            }
                        }
                    }
                    let mut delete_approval_opened = false;
                    let mut delete_approved = false;
                    if !replacement_originals.is_empty() {
                        match android_bridge::request_delete_media_batch(&app, &replacement_originals) {
                            Ok(()) => {
                                delete_approval_opened = true;
                                // Android resolves this confirmation asynchronously.
                                // Poll one source on this worker thread so the app
                                // refreshes only after deletion is actually confirmed.
                                delete_approved = wait_for_android_delete_result(&app, &replacement_originals);
                            }
                            Err(error) => failed.push(format!("Original deletion approval: {error}")),
                        }
                    }

                    // Never stack a Trash confirmation over an unresolved Delete
                    // prompt. The gallery refresh below runs after the result check.
                    let mut post_trash_pending = 0usize;
                    if success_count > 0 && !delete_approval_opened {
                        match android_bridge::scan_gallery(&app) {
                            Ok(fresh) => {
                                let preferred_cleaned_ids: HashSet<String> = fresh.iter()
                                    .filter(|item| is_cleaned_android(item))
                                    .map(|item| item.media_store_id.clone())
                                    .collect();
                                match android_duplicate_trash_preflight(&app, &preferred_cleaned_ids, None) {
                                    Ok(count) => post_trash_pending = count,
                                    Err(error) => failed.push(format!("Post-clean duplicate cleanup: {error}")),
                                }
                            }
                            Err(error) => failed.push(format!("Post-clean gallery refresh: {error}")),
                        }
                    }
                    if success_count > 0 {
                        let notifications_enabled = settings_after.lock()
                            .map(|value| value.notifications_enabled).unwrap_or(false);
                        if notifications_enabled {
                            android_bridge::post_notification(
                                &app, "MetaClean · cleaning finished".into(),
                                format!("{} verified replacements · {} already clean · {} originals confirmed deleted · {} exact duplicates awaiting Trash · {} bytes.", success_count, kept_count, if delete_approved { replacement_originals.len() } else { 0 }, post_trash_pending, format_bytes(bytes_total)),
                            );
                        }
                    }
                    let refreshed = android_bridge::scan_gallery(&app).ok();
                    let mut next_items = refreshed.unwrap_or_else(|| items_after.lock().map(|saved| saved.clone()).unwrap_or_default());
                    // Preserve per-item failures in the refreshed gallery for this
                    // run. A failed source stays visible as ERROR, not READY/SUPPORTED.
                    for item in &mut next_items {
                        if failed_media_ids.contains(&item.media_store_id) {
                            item.state = MediaState::Error;
                        }
                    }
                    if let Ok(mut saved) = items_after.lock() { *saved = next_items.clone(); }
                    if let Ok(mut selected) = selected_after.lock() { selected.clear(); }
                    if let Ok(mut cache) = thumbnails_after.lock() { cache.clear(); }
                    revision_after.fetch_add(1, Ordering::Relaxed);
                    let photos = next_items.iter().filter(|item| is_photo(item.kind)).count();
                    let videos = next_items.iter().filter(|item| item.kind == MediaKind::Video).count();
                    let cleaned = next_items.iter().filter(|item| is_cleaned_android(item)).count();
                    let failures = failed.len();
                    let common_error = failed.first()
                        .and_then(|entry| entry.rsplit_once(": ").map(|(_, reason)| reason))
                        .unwrap_or("Some files could not be cleaned");
                    let short_error: String = common_error.chars().take(112).collect();
                    let delete_note = if replacement_originals.is_empty() {
                        "No originals needed replacing.".to_string()
                    } else if delete_approval_opened && delete_approved {
                        format!("Android confirmed deletion of {} originals. The gallery has been refreshed.", replacement_originals.len())
                    } else if delete_approval_opened {
                        format!("Android did not confirm deletion of {} originals. They remain in the gallery; approve the system prompt and refresh to retry.", replacement_originals.len())
                    } else {
                        format!("{} originals were kept because Android Delete approval could not be opened.", replacement_originals.len())
                    };
                    let ai_note = if ai_visual_groups > 0 {
                        format!(" {} AI visual-match groups found in the selected photos; review only, not auto-deleted.", ai_visual_groups)
                    } else {
                        String::new()
                    };
                    let summary = if failures == 0 {
                        format!("Cleaning complete · {success_count} verified replacements in CLEANED · {kept_count} KEEP (already clean) · {} metadata segments removed · {} processed bytes. {delete_note} {post_trash_pending} exact duplicates awaiting Trash approval.{ai_note}", removed_total, format_bytes(bytes_total))
                    } else {
                        format!("Cleaning finished · {success_count} verified replacements · {kept_count} KEEP · {failures} NOT CLEANED. {short_error}. Unsuccessful originals were left untouched. {delete_note}{ai_note}")
                    };
                    let status = if failures == 0 {
                        if delete_approval_opened && delete_approved {
                            format!("REPLACED {success_count} · ORIGINALS DELETED {} · AI REVIEW {ai_visual_groups}", replacement_originals.len())
                        } else if delete_approval_opened {
                            format!("CLEANED {success_count} · ORIGINALS KEPT {} · DELETE NOT CONFIRMED", replacement_originals.len())
                        } else {
                            format!("CLEANED {success_count} · KEEP {kept_count} · {post_trash_pending} awaiting Trash · AI REVIEW {ai_visual_groups}")
                        }
                    } else {
                        format!("NOT CLEANED · {short_error} · {failures} failed; originals kept")
                    };
                    let items_for_ui = next_items.clone();
                    let cache_for_ui = Arc::clone(&thumbnails_after);
                    let tab_for_queue = tab_after.clone();
                    let query_for_queue = query_after.clone();
                    let weak_done = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak_done.upgrade() {
                            let cached = cache_for_ui.lock().map(|saved| saved.clone()).unwrap_or_default();
                            let (rows, total_visible) = rows_for(
                                &items_for_ui, &tab_after, &query_after, &HashSet::new(), &cached, limit_after,
                            );
                            window.set_photo_count(photos.to_string().into());
                            window.set_video_count(videos.to_string().into());
                            window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                            window.set_visible_media_count(rows.len() as i32);
                            window.set_total_media_count(total_visible as i32);
                            window.set_selection_summary("0 selected".into());
                            window.set_clean_count(cleaned.to_string().into());
                            window.set_activity_summary(summary.into());
                            window.set_inspection_summary(if delete_approval_opened && delete_approved {
                                format!("{success_count} verified replacements are in MetaClean/CLEANED. Android confirmed deletion of {} originals and the gallery has been refreshed.", replacement_originals.len()).into()
                            } else if delete_approval_opened {
                                format!("{success_count} verified replacements are in MetaClean/CLEANED. Android did not confirm deletion of {} originals; they remain available.", replacement_originals.len()).into()
                            } else if failures == 0 {
                                format!("{success_count} verified replacements saved in MetaClean/CLEANED. {kept_count} files were already clean. Originals without Android approval were left untouched.").into()
                            } else {
                                format!("{success_count} replacements created; {failures} files were not cleaned. Review Activity for details.").into()
                            });
                            window.set_status_kind(
                                if failures == 0 && (!delete_approval_opened || delete_approved) {
                                    "success".into()
                                } else {
                                    "warning".into()
                                }
                            );
                            window.set_status_message(status.into());
                            window.set_can_delete_selected(false);
                            window.set_has_selection(false);
                            window.set_can_clean_selected(false);
                        }
                    });
                    queue_android_gallery_previews(
                        app.clone(), next_items, tab_for_queue, query_for_queue, limit_after,
                        selected_after, thumbnails_after, revision_after, weak,
                    );
                });
            }

            "identity-custom" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let selected_id = window.get_selected_media_id().to_string();
                let Some(item) = items.lock().ok().and_then(|saved| saved.iter().find(|item| item.media_store_id == selected_id).cloned()) else {
                    window.set_status_message("Select a still image first.".into());
                    return;
                };
                let profile = android_profile_from_window(&window);
                let remove_content_credentials = window.get_remove_content_credentials();
                if let Ok(mut current) = saved_profile.lock() {
                    *current = Some(profile.clone());
                }
                export_android_identity_copy(bridge_app.clone(), item, profile, remove_content_credentials, weak_window.clone());
            }
            "identity-generic" | "identity-pseudonym" | "identity-remove" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let selected_id = window.get_selected_media_id().to_string();
                let Some(item) = items.lock().ok().and_then(|saved| saved.iter().find(|item| item.media_store_id == selected_id).cloned()) else {
                    window.set_status_message("Select a still image first.".into());
                    return;
                };
                let profile = match action.as_str() {
                    "identity-generic" => identity::IdentityProfile::generic_camera(),
                    "identity-pseudonym" => identity::IdentityProfile::pseudonymized(identity::installation_salt()),
                    _ => identity::IdentityProfile::privacy_clean(),
                };
                let remove_content_credentials = window.get_remove_content_credentials();
                populate_android_profile_controls(&window, &profile);
                if let Ok(mut current) = saved_profile.lock() {
                    *current = Some(profile.clone());
                }
                export_android_identity_copy(bridge_app.clone(), item, profile, remove_content_credentials, weak_window.clone());
            }
            "identity-save" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let profile = android_profile_from_window(&window);
                match identity::save_profile(&profile) {
                    Ok(path) => {
                        refresh_android_profile_names(&window);
                        let selected = path.file_stem().and_then(|value| value.to_str()).unwrap_or("Custom").replace('-', " ");
                        window.set_selected_profile_name(selected.into());
                        if let Ok(mut current) = saved_profile.lock() {
                            *current = Some(profile.clone());
                        }
                        window.set_status_message(format!("Saved cleaning choices '{}'.", profile.name).into());
                    }
                    Err(error) => window.set_status_message(format!("Profile could not be saved: {error}").into()),
                }
            }
            "identity-refresh-profiles" => {
                if let Some(window) = weak_window.upgrade() {
                    refresh_android_profile_names(&window);
                    window.set_status_message("Saved choices refreshed.".into());
                }
            }
            "identity-load-saved" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let name = window.get_selected_profile_name().to_string();
                match identity::load_profile(&name) {
                    Ok(profile) => {
                        populate_android_profile_controls(&window, &profile);
                        if let Ok(mut current) = saved_profile.lock() {
                            *current = Some(profile.clone());
                        }
                        window.set_status_message(format!("Loaded saved choices '{}'.", profile.name).into());
                    }
                    Err(error) => window.set_status_message(format!("Could not load profile: {error}").into()),
                }
            }
            "identity-apply-saved" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let selected_id = window.get_selected_media_id().to_string();
                let Some(item) = items.lock().ok().and_then(|saved| saved.iter().find(|item| item.media_store_id == selected_id).cloned()) else {
                    window.set_status_message("Select a still image first.".into());
                    return;
                };
                let selected = window.get_selected_profile_name().to_string();
                let profile = if selected == "Custom" {
                    saved_profile.lock().ok().and_then(|current| current.clone())
                        .unwrap_or_else(|| android_profile_from_window(&window))
                } else {
                    match identity::load_profile(&selected) {
                        Ok(profile) => profile,
                        Err(error) => {
                            window.set_status_message(format!("Could not load profile: {error}").into());
                            return;
                        }
                    }
                };
                if let Ok(mut current) = saved_profile.lock() {
                    *current = Some(profile.clone());
                }
                let remove_content_credentials = window.get_remove_content_credentials();
                export_android_identity_copy(bridge_app.clone(), item, profile, remove_content_credentials, weak_window.clone());
            }
            "delete-confirmed" => {
                let Some(window) = weak_window.upgrade() else { return; };
                if !android_bridge::supports_delete_requests(&bridge_app) {
                    window.set_can_delete_selected(false);
                    window.set_status_message("Android cannot provide scoped delete approval on this version. Original remains untouched.".into());
                    return;
                }
                let selected_id = window.get_selected_media_id().to_string();
                let Some(item) = items.lock().ok()
                    .and_then(|saved| saved.iter().find(|entry| entry.media_store_id == selected_id).cloned()) else {
                    window.set_can_delete_selected(false);
                    window.set_status_message("Selected gallery item is no longer available. Scan again.".into());
                    return;
                };
                window.set_can_delete_selected(false);
                match android_bridge::request_delete_media(&bridge_app, &item.content_uri) {
                    Ok(()) => window.set_status_message("Android's system delete confirmation is open. The item is deleted only if you approve it; scan again afterward to refresh the gallery.".into()),
                    Err(error) => window.set_status_message(format!("Delete confirmation could not be opened: {error}. Original remains untouched.").into()),
                }
            }
            "Activity" => {
                let weak = weak_window.clone();
                let app_for_duplicates = bridge_app.clone();
                let groups_store = Arc::clone(&duplicate_groups);
                let items_store = Arc::clone(&items);
                let trash_supported = android_bridge::supports_trash_requests(&bridge_app);
                let duplicate_action_label = if trash_supported {
                    "Move extra copies to Android Trash"
                } else {
                    "Android 11+ required for Trash"
                };
                if let Some(window) = weak_window.upgrade() {
                    window.set_duplicate_groups(slint::ModelRc::from(Vec::<DuplicateGroupRow>::new().as_slice()));
                    window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                    window.set_selected_duplicate_group_id("".into());
                    window.set_selected_duplicate_keep_id("".into());
                    window.set_duplicate_all_selected(false);
                    window.set_duplicate_action_enabled(false);
                    window.set_duplicate_action_label(duplicate_action_label.into());
                    window.set_activity_summary("Refreshing the gallery before the exact duplicate scan…".into());
                    window.set_status_message("Checking current gallery items, including the result of any previous Trash approval…".into());
                }
                std::thread::spawn(move || {
                    let scanned = match android_bridge::scan_gallery(&app_for_duplicates) {
                        Ok(scanned) => scanned,
                        Err(error) => {
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(window) = weak.upgrade() {
                                    window.set_activity_summary(format!("Gallery refresh failed: {error}").into());
                                    window.set_status_message(format!("Could not refresh the gallery before duplicate scanning: {error}").into());
                                }
                            });
                            return;
                        }
                    };
                    if let Ok(mut saved) = items_store.lock() { *saved = scanned.clone(); }
                    let workers = std::thread::available_parallelism()
                        .map(usize::from)
                        .unwrap_or(2)
                        .clamp(1, 8)
                        .min(scanned.len().max(1));
                    let _ = slint::invoke_from_event_loop({
                        let weak_progress = weak.clone();
                        let count = scanned.len();
                        move || {
                            if let Some(window) = weak_progress.upgrade() {
                                window.set_activity_summary(format!("Running exact duplicate review for {count} current gallery items…").into());
                                window.set_status_message(format!("Hashing {count} files with up to {workers} workers… originals remain untouched.").into());
                            }
                        }
                    });
                    use std::sync::atomic::{AtomicUsize, Ordering};
                    let next_index = AtomicUsize::new(0);
                    let hashed = Mutex::new(Vec::new());
                    let failures = Mutex::new(Vec::new());
                    std::thread::scope(|scope| {
                        for _ in 0..workers {
                            let app = app_for_duplicates.clone();
                            let next_index = &next_index;
                            let hashed = &hashed;
                            let failures = &failures;
                            let scanned = &scanned;
                            scope.spawn(move || {
                                loop {
                                    let index = next_index.fetch_add(1, Ordering::Relaxed);
                                    let Some(item) = scanned.get(index) else { break; };
                                    let file = match android_bridge::open_media_file(&app, &item.content_uri) {
                                        Ok(file) => file,
                                        Err(error) => {
                                            if let Ok(mut failed) = failures.lock() {
                                                failed.push(format!("{}: could not open ({error})", item.display_name));
                                            }
                                            continue;
                                        }
                                    };
                                    let digest = match hash::sha256_reader(file) {
                                        Ok(digest) => digest,
                                        Err(error) => {
                                            if let Ok(mut failed) = failures.lock() {
                                                failed.push(format!("{}: could not hash ({error})", item.display_name));
                                            }
                                            continue;
                                        }
                                    };
                                    if let Ok(mut results) = hashed.lock() {
                                        results.push(duplicates::HashedMedia {
                                            media_store_id: item.media_store_id.clone(),
                                            display_name: item.display_name.clone(),
                                            size_bytes: digest.bytes_read,
                                            sha256: hash::hex_digest(&digest.sha256),
                                        });
                                    }
                                }
                            });
                        }
                    });
                    let failures = failures.into_inner().unwrap_or_default();
                    if !failures.is_empty() {
                        let error = format!(
                            "Could not verify {} gallery files, so the duplicate scan was stopped: {}",
                            failures.len(),
                            failures.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
                        );
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(window) = weak.upgrade() {
                                if let Ok(mut current) = groups_store.lock() { current.clear(); }
                                window.set_duplicate_groups(slint::ModelRc::from(Vec::<DuplicateGroupRow>::new().as_slice()));
                                window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                                window.set_activity_summary(error.clone().into());
                                window.set_status_message(error.into());
                            }
                        });
                        return;
                    }
                    let hashed = hashed.into_inner().unwrap_or_default();
                    let grouped = duplicates::exact_groups(hashed);
                    let reclaimable = grouped.iter().map(|group| group.reclaimable_bytes).sum::<u64>();
                    let summary = if grouped.is_empty() {
                        format!("{} accessible files hashed with {} workers. No exact duplicate groups found.", scanned.len(), workers)
                    } else {
                        format!(
                            "{} exact duplicate groups · {} potentially reclaimable. Choose one copy to keep in each group; extras are moved only after Android asks for approval.",
                            grouped.len(), format_bytes(reclaimable)
                        )
                    };
                    if let Ok(mut saved) = groups_store.lock() {
                        *saved = grouped.clone();
                    }
                    let group_rows = duplicate_group_rows(&grouped, "");
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak.upgrade() {
                            window.set_duplicate_groups(slint::ModelRc::from(group_rows.as_slice()));
                            window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                            window.set_selected_duplicate_group_id("".into());
                            window.set_selected_duplicate_keep_id("".into());
                            window.set_duplicate_all_selected(false);
                            window.set_duplicate_action_enabled(false);
                            window.set_activity_summary(summary.into());
                            window.set_status_message(format!("Exact duplicate scan complete · {workers} workers · originals untouched. Select a group to review it.").into());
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
                    window.set_status_message("Run an exact duplicate scan first. No duplicate groups are available.".into());
                    return;
                }
                let select_all = !window.get_duplicate_all_selected();
                window.set_duplicate_all_selected(select_all);
                window.set_selected_duplicate_group_id("".into());
                window.set_selected_duplicate_keep_id("".into());
                window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                window.set_duplicate_action_enabled(select_all);
                window.set_duplicate_action_label(if select_all {
                    format!("Move all extra copies to Android Trash · {} groups", groups.len()).into()
                } else {
                    "Move extra copies to Android Trash".into()
                });
                window.set_status_message(if select_all {
                    format!("All {} duplicate groups selected. One copy per group will be kept automatically; all other exact matches will be sent to Android Trash.", groups.len()).into()
                } else {
                    "Select all cleared. Choose a group to pick a specific copy to keep.".into()
                });
            }
            "duplicate-select-group" => {
                let Some(window) = weak_window.upgrade() else { return; };
                window.set_duplicate_all_selected(false);
                window.set_duplicate_action_label("Move extra copies to Android Trash".into());
                let group_id = window.get_selected_duplicate_group_id().to_string();
                let groups = duplicate_groups.lock().map(|saved| saved.clone()).unwrap_or_default();
                let Some(group) = groups.iter().find(|group| group.sha256 == group_id) else {
                    window.set_status_message("That duplicate group is no longer available. Run the scan again.".into());
                    return;
                };
                let rows = duplicate_member_rows(group, "");
                let group_rows = duplicate_group_rows(&groups, &group_id);
                window.set_duplicate_groups(slint::ModelRc::from(group_rows.as_slice()));
                window.set_duplicate_members(slint::ModelRc::from(rows.as_slice()));
                window.set_selected_duplicate_keep_id("".into());
                window.set_duplicate_action_enabled(false);
                window.set_status_message(format!("Choose which copy of this {}-file group to keep.", group.media.len()).into());
            }
            "duplicate-select-keep" => {
                let Some(window) = weak_window.upgrade() else { return; };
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
                let rows = duplicate_member_rows(group, &keep_id);
                window.set_duplicate_members(slint::ModelRc::from(rows.as_slice()));
                let trash_supported = android_bridge::supports_trash_requests(&bridge_app);
                window.set_duplicate_action_enabled(group.media.len() > 1 && trash_supported);
                window.set_status_message(if trash_supported {
                    "Keeper selected. Android will ask for approval before moving the other exact matches to Trash.".into()
                } else {
                    "Moving matches to Android Trash requires Android 11 or newer. No files were changed.".into()
                });
            }
            "duplicate-apply" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let all_selected = window.get_duplicate_all_selected();
                let groups = duplicate_groups.lock().map(|saved| saved.clone()).unwrap_or_default();
                let (preferred_keep_ids, only_group_hash) = if all_selected {
                    (HashSet::new(), None)
                } else {
                    let group_id = window.get_selected_duplicate_group_id().to_string();
                    let keep_id = window.get_selected_duplicate_keep_id().to_string();
                    let Some(group) = groups.iter().find(|group| group.sha256 == group_id) else {
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("That duplicate group is no longer available. Run the scan again.".into());
                        return;
                    };
                    if !group.media.iter().any(|member| member.media_store_id == keep_id) {
                        window.set_duplicate_action_enabled(false);
                        window.set_status_message("Choose which copy to keep before moving duplicates.".into());
                        return;
                    }
                    (HashSet::from([keep_id]), Some(group_id))
                };
                if groups.is_empty() {
                    window.set_duplicate_action_enabled(false);
                    window.set_status_message("No duplicate groups are available to move.".into());
                    return;
                }
                if !android_bridge::supports_trash_requests(&bridge_app) {
                    window.set_duplicate_action_enabled(false);
                    window.set_status_message("Moving duplicates to Android Trash requires Android 11 or newer. No files were changed.".into());
                    return;
                }

                window.set_duplicate_action_enabled(false);
                window.set_status_message("Refreshing and rechecking every exact match before opening Android Trash…".into());
                let app = bridge_app.clone();
                let groups_store = Arc::clone(&duplicate_groups);
                let items_store = Arc::clone(&items);
                let weak_trash = weak_window.clone();
                std::thread::spawn(move || {
                    let result = android_duplicate_trash_preflight(&app, &preferred_keep_ids, only_group_hash.as_deref());
                    let refreshed = android_bridge::scan_gallery(&app);
                    if let Ok(scanned) = refreshed.as_ref() {
                        if let Ok(mut saved) = items_store.lock() { *saved = scanned.clone(); }
                    }
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak_trash.upgrade() {
                            if let Ok(mut current) = groups_store.lock() { current.clear(); }
                            window.set_duplicate_groups(slint::ModelRc::from(Vec::<DuplicateGroupRow>::new().as_slice()));
                            window.set_duplicate_members(slint::ModelRc::from(Vec::<DuplicateMemberRow>::new().as_slice()));
                            window.set_selected_duplicate_group_id("".into());
                            window.set_selected_duplicate_keep_id("".into());
                            window.set_duplicate_all_selected(false);
                            window.set_duplicate_action_enabled(false);
                            window.set_duplicate_action_label("Move extra copies to Android Trash".into());
                            match result {
                                Ok(0) => window.set_status_message("No exact duplicate extras remain after the fresh scan.".into()),
                                Ok(count) => window.set_status_message(format!(
                                    "Android's system Trash confirmation is open for {count} freshly verified extra copies. Approve it, then run Find duplicate files again to confirm only KEEP copies remain."
                                ).into()),
                                Err(error) => window.set_status_message(format!("Could not prepare the Trash request: {error}. No files were changed by this request.").into()),
                            }
                        }
                    });
                });
            }
            "video-duplicates" => {
                let Some(window) = weak_window.upgrade() else { return; };
                window.set_status_message("Refreshing the video gallery and starting local frame decoding…".into());
                window.set_activity_summary("Five frames are sampled from each video using Android's built-in decoder. Originals remain untouched.".into());
                let app = bridge_app.clone();
                let items_store = Arc::clone(&items);
                let weak_video = weak_window.clone();
                std::thread::spawn(move || {
                    const VIDEO_SCAN_LIMIT: usize = 1_000;
                    let result = (|| -> Result<(String, usize, usize, usize, usize), String> {
                        let scanned = android_bridge::scan_gallery(&app)?;
                        let videos: Vec<MediaItem> = scanned.iter()
                            .filter(|item| item.kind == MediaKind::Video)
                            .take(VIDEO_SCAN_LIMIT)
                            .cloned()
                            .collect();
                        let total_videos = scanned.iter().filter(|item| item.kind == MediaKind::Video).count();
                        if let Ok(mut saved) = items_store.lock() { *saved = scanned; }
                        if videos.is_empty() {
                            return Ok((
                                "No accessible videos were found in the current gallery.".into(),
                                0, 0, 0, 0
                            ));
                        }

                        let mut fingerprints = Vec::with_capacity(videos.len());
                        let mut skipped = 0usize;
                        let mut first_error = None;
                        for (index, item) in videos.iter().enumerate() {
                            let decoded = match android_bridge::decode_video_samples(&app, &item.content_uri) {
                                Ok(decoded) => decoded,
                                Err(error) => {
                                    skipped += 1;
                                    if first_error.is_none() { first_error = Some(format!("{}: {error}", item.display_name)); }
                                    continue;
                                }
                            };
                            let mut file = match android_bridge::open_media_file(&app, &item.content_uri) {
                                Ok(file) => file,
                                Err(error) => {
                                    skipped += 1;
                                    if first_error.is_none() { first_error = Some(format!("{}: could not open for hashing ({error})", item.display_name)); }
                                    continue;
                                }
                            };
                            let size = match file.metadata() {
                                Ok(metadata) => metadata.len(),
                                Err(error) => {
                                    skipped += 1;
                                    if first_error.is_none() { first_error = Some(format!("{}: file size could not be read ({error})", item.display_name)); }
                                    continue;
                                }
                            };
                            let mut fingerprint = match crate::dedup::fingerprint_reader(
                                &mut file,
                                crate::dedup::FingerprintMetadata {
                                    path: item.content_uri.clone(),
                                    filename: item.display_name.clone(),
                                    size_bytes: size,
                                    container: "video".to_string(),
                                    duration_ms: Some(decoded.duration_ms),
                                    has_video: true,
                                    has_audio: false,
                                },
                            ) {
                                Ok(fingerprint) => fingerprint,
                                Err(error) => {
                                    skipped += 1;
                                    if first_error.is_none() { first_error = Some(format!("{}: fingerprint failed ({error})", item.display_name)); }
                                    continue;
                                }
                            };
                            fingerprint.frames = match crate::dedup::fingerprint_sampled_frames(
                                &decoded.frames,
                                decoded.rotation_degrees,
                            ) {
                                Some(frames) => frames,
                                None => {
                                    skipped += 1;
                                    if first_error.is_none() { first_error = Some(format!("{}: decoder returned incomplete frame samples", item.display_name)); }
                                    continue;
                                }
                            };
                            fingerprints.push(fingerprint);
                            if (index + 1) % 10 == 0 || index + 1 == videos.len() {
                                let done = index + 1;
                                let total = videos.len();
                                let weak_progress = weak_video.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(window) = weak_progress.upgrade() {
                                        window.set_status_message(format!("Decoded {done} of {total} videos · five local frame samples per file").into());
                                    }
                                });
                            }
                        }

                        let report = crate::dedup::scan(
                            &fingerprints,
                            crate::dedup::DEFAULT_REVIEW_THRESHOLD,
                        );
                        let labels: HashMap<String, String> = videos.iter()
                            .map(|item| (item.content_uri.clone(), item.display_name.clone()))
                            .collect();
                        let mut lines = vec![
                            format!(
                                "Video frame review · {} decoded · {} skipped",
                                fingerprints.len(), skipped
                            ),
                            "Five presentation-time frames per video · dHash + pHash · local processing only. Similarity candidates are suggestions; nothing can be sent to Trash from this report.".into(),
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
                        if group_count == 0 {
                            lines.push("No visually similar video groups met the review threshold. Originals are untouched.".into());
                        }
                        if let Some(error) = first_error {
                            lines.push(format!("Example skipped item: {error}"));
                        }
                        Ok((lines.join("\n"), fingerprints.len(), skipped, group_count, total_videos))
                    })();

                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak_video.upgrade() {
                            match result {
                                Ok((summary, decoded, skipped, groups, total)) => {
                                    window.set_activity_summary(summary.into());
                                    window.set_status_message(format!(
                                        "Video frame review complete · {decoded}/{total} decoded · {skipped} skipped · {groups} review groups · no files changed."
                                    ).into());
                                }
                                Err(error) => {
                                    window.set_activity_summary(format!("Video review could not run: {error}").into());
                                    window.set_status_message("Video frame review stopped. No files were changed.".into());
                                }
                            }
                        }
                    });
                });
            }
            "visual-duplicates" => {
                let Some(window) = weak_window.upgrade() else { return; };
                window.set_status_message("Refreshing photos for offline AI visual review…".into());
                window.set_activity_summary("The vision model is embedded in MetaClean. Images stay on this device.".into());
                let app = bridge_app.clone();
                let items_store = Arc::clone(&items);
                let weak_visual = weak_window.clone();
                std::thread::spawn(move || {
                    let result = (|| -> Result<crate::visual_duplicates::VisualScan, String> {
                        use std::io::BufReader;
                        let scanned = android_bridge::scan_gallery(&app)?;
                        let sources = scanned.iter()
                            .filter(|item| matches!(
                                item.kind,
                                MediaKind::Photo | MediaKind::AnimatedImage | MediaKind::RawPhoto
                            ))
                            .map(|item| crate::visual_duplicates::VisualSource {
                                id: item.content_uri.clone(),
                                name: item.display_name.clone(),
                                path: std::path::PathBuf::from(&item.content_uri),
                                size_bytes: item.size_bytes,
                            })
                            .collect::<Vec<_>>();
                        let report = crate::visual_duplicates::scan_sources_with_ai(
                            &sources,
                            5_000,
                            |source| {
                                android_bridge::open_media_file(&app, &source.id)
                                    .map(BufReader::new)
                            },
                        )?;
                        if let Ok(mut saved) = items_store.lock() {
                            *saved = scanned;
                        }
                        Ok(report)
                    })();

                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak_visual.upgrade() {
                            match result {
                                Ok(report) => {
                                    let mut lines = vec![
                                        format!(
                                            "Offline visual review · {} photos analysed · {} skipped",
                                            report.scanned, report.skipped
                                        ),
                                        "dHash + pHash + on-device AI features. Review candidates only; nothing was changed or deleted.".into(),
                                    ];
                                    if report.limit_reached {
                                        lines.push("The scan limit is 5,000 photos. Choose a smaller selection for the rest.".into());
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
                                    let count = report.groups.len();
                                    let scanned = report.scanned;
                                    let skipped = report.skipped;
                                    window.set_activity_summary(lines.join("
").into());
                                    window.set_status_message(format!(
                                        "Offline visual review finished · {scanned} analysed · {skipped} skipped · {count} candidate groups · originals untouched."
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
            "LAN" => {
                #[cfg(feature = "lan")]
                {
                    let current = lan_host.lock().ok().and_then(|mut host| host.take());
                    if let Some(current) = current {
                        current.stop();
                        if let Some(window) = weak_window.upgrade() {
                            let empty_links: Vec<crate::LanLink> = Vec::new();
                            window.set_lan_links(slint::ModelRc::from(empty_links.as_slice()));
                            window.set_lan_running(false);
                            window.set_lan_summary("Hosting stopped. All temporary upload links have been revoked.".into());
                            window.set_status_message("Private LAN host stopped.".into());
                        }
                    } else {
                        let private_temp = bridge_app.internal_data_path()
                            .map(|path| path.join("MetaClean").join("cache"));
                        match lan::start_host_with_temp_directory(private_temp) {
                            Ok(started) => {
                                let urls = started.urls().to_vec();
                                if let Ok(mut host) = lan_host.lock() {
                                    *host = Some(started);
                                }
                                if let Some(window) = weak_window.upgrade() {
                                    let links: Vec<crate::LanLink> = urls.iter()
                                        .map(|url| crate::LanLink {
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
                                window.set_lan_summary(format!("LAN host could not start: {error}").into());
                                window.set_status_message("LAN host did not start.".into());
                            },
                        }
                    }
                }
            }
            "open-lan-link" => {
                if let Some(window) = weak_window.upgrade() {
                    let url = window.get_selected_lan_link().to_string();
                    if !url.is_empty() {
                        window.set_status_message("Opening the private upload page in your browser…".into());
                        android_bridge::open_external_url(&bridge_app, url);
                    }
                }
            }
            "copy-lan-link" => {
                if let Some(window) = weak_window.upgrade() {
                    let url = window.get_selected_lan_link().to_string();
                    if !url.is_empty() {
                        window.set_status_message("Copying the private upload link to your clipboard…".into());
                        android_bridge::copy_text_to_clipboard(&bridge_app, url);
                    }
                }
            }
            "Settings" => {
                if let Some(window) = weak_window.upgrade() {
                    window.set_inspection_summary(format!(
                        "This device's gallery access is permission-scoped.
Identity profiles are stored in app-private files.
Per-file rewrite limit: {}.",
                        format_bytes(processing::max_rewrite_bytes())
                    ).into());
                    window.set_status_message("Settings and identity profiles are stored locally.".into());
                }
            }
            _ => {}
        }
    });

    if let Err(error) = window.run() {
        log_android_startup_error(&format!("MetaClean UI stopped: {error}"));
    }
    #[cfg(feature = "lan")]
    if let Ok(mut host) = lan_host.lock() {
        if let Some(host) = host.take() {
            host.stop();
        }
    }
}

#[cfg(target_os = "android")]
fn android_policy(value: String, policy: &str) -> identity::FieldPolicy {
    match policy {
        "Keep" => identity::FieldPolicy::Preserve,
        "Pseudonymize" => identity::FieldPolicy::Pseudonymize,
        "Remove" => identity::FieldPolicy::Remove,
        _ if value.trim().is_empty() => identity::FieldPolicy::Remove,
        _ => identity::FieldPolicy::Replace(value),
    }
}

#[cfg(target_os = "android")]
fn android_profile_from_window(window: &MainWindow) -> identity::IdentityProfile {
    let mut profile = identity::IdentityProfile::privacy_clean();
    let name = window.get_identity_profile_name().to_string();
    if !name.trim().is_empty() { profile.name = name; }
    profile.salt = identity::installation_salt();
    for (field, value, policy) in [
        (identity::IdentityField::Make, window.get_camera_make().to_string(), window.get_make_policy().to_string()),
        (identity::IdentityField::Model, window.get_camera_model().to_string(), window.get_model_policy().to_string()),
        (identity::IdentityField::Software, window.get_identity_software().to_string(), window.get_software_policy().to_string()),
        (identity::IdentityField::Creator, window.get_identity_creator().to_string(), window.get_creator_policy().to_string()),
        (identity::IdentityField::Copyright, window.get_identity_copyright().to_string(), window.get_copyright_policy().to_string()),
        (identity::IdentityField::Description, window.get_identity_description().to_string(), window.get_description_policy().to_string()),
        (identity::IdentityField::CaptureTime, window.get_identity_capture_time().to_string(), window.get_capture_time_policy().to_string()),
        (identity::IdentityField::ImageUniqueId, window.get_identity_image_unique_id().to_string(), window.get_image_unique_id_policy().to_string()),
        (identity::IdentityField::OwnerName, window.get_identity_owner_name().to_string(), window.get_owner_name_policy().to_string()),
        (identity::IdentityField::CameraSerialNumber, window.get_identity_camera_serial().to_string(), window.get_camera_serial_policy().to_string()),
        (identity::IdentityField::LensMake, window.get_identity_lens_make().to_string(), window.get_lens_make_policy().to_string()),
        (identity::IdentityField::LensModel, window.get_identity_lens_model().to_string(), window.get_lens_model_policy().to_string()),
        (identity::IdentityField::LensSerialNumber, window.get_identity_lens_serial().to_string(), window.get_lens_serial_policy().to_string()),
    ] {
        profile.set_policy(field, android_policy(value, &policy));
    }
    profile
}

#[cfg(target_os = "android")]
fn android_policy_label(policy: &identity::FieldPolicy) -> &'static str {
    match policy {
        identity::FieldPolicy::Preserve => "Keep",
        identity::FieldPolicy::Remove => "Remove",
        identity::FieldPolicy::Replace(_) => "Replace",
        identity::FieldPolicy::Pseudonymize => "Pseudonymize",
    }
}

#[cfg(target_os = "android")]
fn populate_android_profile_controls(window: &MainWindow, profile: &identity::IdentityProfile) {
    let value = |field: identity::IdentityField| -> String {
        match profile.fields.get(&field) {
            Some(identity::FieldPolicy::Replace(value)) => value.clone(),
            _ => String::new(),
        }
    };
    let policy = |field: identity::IdentityField| -> &'static str {
        profile.fields.get(&field).map(android_policy_label).unwrap_or("Remove")
    };
    window.set_identity_profile_name(profile.name.clone().into());
    window.set_camera_make(value(identity::IdentityField::Make).into());
    window.set_make_policy(policy(identity::IdentityField::Make).into());
    window.set_camera_model(value(identity::IdentityField::Model).into());
    window.set_model_policy(policy(identity::IdentityField::Model).into());
    window.set_identity_software(value(identity::IdentityField::Software).into());
    window.set_software_policy(policy(identity::IdentityField::Software).into());
    window.set_identity_creator(value(identity::IdentityField::Creator).into());
    window.set_creator_policy(policy(identity::IdentityField::Creator).into());
    window.set_identity_copyright(value(identity::IdentityField::Copyright).into());
    window.set_copyright_policy(policy(identity::IdentityField::Copyright).into());
    window.set_identity_description(value(identity::IdentityField::Description).into());
    window.set_description_policy(policy(identity::IdentityField::Description).into());
    window.set_identity_capture_time(value(identity::IdentityField::CaptureTime).into());
    window.set_capture_time_policy(policy(identity::IdentityField::CaptureTime).into());
    window.set_identity_image_unique_id(value(identity::IdentityField::ImageUniqueId).into());
    window.set_image_unique_id_policy(policy(identity::IdentityField::ImageUniqueId).into());
    window.set_identity_owner_name(value(identity::IdentityField::OwnerName).into());
    window.set_owner_name_policy(policy(identity::IdentityField::OwnerName).into());
    window.set_identity_camera_serial(value(identity::IdentityField::CameraSerialNumber).into());
    window.set_camera_serial_policy(policy(identity::IdentityField::CameraSerialNumber).into());
    window.set_identity_lens_make(value(identity::IdentityField::LensMake).into());
    window.set_lens_make_policy(policy(identity::IdentityField::LensMake).into());
    window.set_identity_lens_model(value(identity::IdentityField::LensModel).into());
    window.set_lens_model_policy(policy(identity::IdentityField::LensModel).into());
    window.set_identity_lens_serial(value(identity::IdentityField::LensSerialNumber).into());
    window.set_lens_serial_policy(policy(identity::IdentityField::LensSerialNumber).into());
}

#[cfg(target_os = "android")]
fn duplicate_group_rows(
    groups: &[duplicates::DuplicateGroup],
    selected_id: &str,
) -> Vec<DuplicateGroupRow> {
    groups.iter().take(500).enumerate().map(|(index, group)| DuplicateGroupRow {
        group_id: group.sha256.clone().into(),
        title: format!("Group {} · {} identical copies", index + 1, group.media.len()).into(),
        detail: format!(
            "KEEP: {} · {} extra copies · {} each",
            group.media.first().map(|member| member.display_name.as_str()).unwrap_or("first verified copy"),
            group.media.len().saturating_sub(1),
            format_bytes(group.size_bytes)
        ).into(),
        selected: group.sha256 == selected_id,
    }).collect()
}

#[cfg(target_os = "android")]
fn duplicate_member_rows(
    group: &duplicates::DuplicateGroup,
    keep_id: &str,
) -> Vec<DuplicateMemberRow> {
    group.media.iter().map(|member| DuplicateMemberRow {
        member_id: member.media_store_id.clone().into(),
        display_name: member.display_name.clone().into(),
        detail: format!("Exact match · {}", format_bytes(member.size_bytes)).into(),
        selected_to_keep: member.media_store_id == keep_id,
    }).collect()
}

#[cfg(target_os = "android")]
fn android_duplicate_trash_preflight(
    app: &slint::android::AndroidApp,
    preferred_keep_ids: &HashSet<String>,
    only_group_hash: Option<&str>,
) -> Result<usize, String> {
    let scanned = android_bridge::scan_gallery(app)?;
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(2)
        .clamp(1, 8)
        .min(scanned.len().max(1));
    let next_index = std::sync::atomic::AtomicUsize::new(0);
    let hashed = Mutex::new(Vec::new());
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let app = app.clone();
            let next_index = &next_index;
            let hashed = &hashed;
            let failures = &failures;
            let scanned = &scanned;
            scope.spawn(move || loop {
                let index = next_index.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(item) = scanned.get(index) else { break; };
                let file = match android_bridge::open_media_file(&app, &item.content_uri) {
                    Ok(file) => file,
                    Err(error) => {
                        if let Ok(mut failed) = failures.lock() {
                            failed.push(format!("{}: could not open ({error})", item.display_name));
                        }
                        continue;
                    }
                };
                let digest = match hash::sha256_reader(file) {
                    Ok(digest) => digest,
                    Err(error) => {
                        if let Ok(mut failed) = failures.lock() {
                            failed.push(format!("{}: could not hash ({error})", item.display_name));
                        }
                        continue;
                    }
                };
                if let Ok(mut results) = hashed.lock() {
                    results.push(duplicates::HashedMedia {
                        media_store_id: item.media_store_id.clone(),
                        display_name: item.display_name.clone(),
                        size_bytes: digest.bytes_read,
                        sha256: hash::hex_digest(&digest.sha256),
                    });
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap_or_default();
    if !failures.is_empty() {
        return Err(format!(
            "Could not verify {} gallery files, so duplicate cleanup was stopped: {}",
            failures.len(),
            failures.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    let mut groups = duplicates::exact_groups(hashed.into_inner().unwrap_or_default());
    if let Some(group_hash) = only_group_hash {
        groups.retain(|group| group.sha256 == group_hash);
    }
    if groups.is_empty() {
        return Ok(0);
    }
    if !android_bridge::supports_trash_requests(app) {
        return Err(format!(
            "{} exact duplicate groups were found, but Android Trash approval requires Android 11 or newer. Clean was paused; originals remain unchanged.",
            groups.len()
        ));
    }

    let uri_by_id: HashMap<String, String> = scanned.iter()
        .map(|item| (item.media_store_id.clone(), item.content_uri.clone()))
        .collect();
    let mut content_uris = Vec::new();
    let mut seen = HashSet::new();
    for group in &groups {
        let keeper = group.media.iter()
            .find(|member| preferred_keep_ids.contains(&member.media_store_id))
            .or_else(|| group.media.first())
            .ok_or_else(|| "A duplicate group had no keeper candidate.".to_string())?;
        for member in group.media.iter().filter(|member| member.media_store_id != keeper.media_store_id) {
            let uri = uri_by_id.get(&member.media_store_id)
                .ok_or_else(|| format!("{} is no longer in the gallery index. Refresh and retry.", member.display_name))?;
            if seen.insert(uri.clone()) {
                content_uris.push(uri.clone());
            }
        }
    }
    if content_uris.is_empty() {
        return Ok(0);
    }
    android_bridge::request_trash_media(app, &content_uris)?;
    Ok(content_uris.len())
}

#[cfg(target_os = "android")]
fn refresh_android_profile_names(window: &MainWindow) {
    let mut names = vec![slint::SharedString::from("Custom")];
    if let Ok(saved) = identity::list_saved_profiles() {
        names.extend(saved.into_iter().map(slint::SharedString::from));
    }
    window.set_profile_names(slint::ModelRc::from(names.as_slice()));
}

#[cfg(target_os = "android")]
fn export_android_identity_copy(
    app: slint::android::AndroidApp,
    item: MediaItem,
    profile: identity::IdentityProfile,
    remove_content_credentials: bool,
    weak: slint::Weak<MainWindow>,
) {
    if let Some(window) = weak.upgrade() {
        window.set_status_message("Preparing a cleaned copy…".into());
    }
    std::thread::spawn(move || {
        let preferred_keep_ids = HashSet::from([item.media_store_id.clone()]);
        match android_duplicate_trash_preflight(&app, &preferred_keep_ids, None) {
            Ok(count) if count > 0 => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak.upgrade() {
                        window.set_activity_summary(format!("{} exact duplicate copies were selected for Android Trash. Approve the system prompt, then run Clean again.", count).into());
                        window.set_status_message(format!("Android Trash approval opened for {count} extra copies. The clean copy has not been created yet.").into());
                    }
                });
                return;
            }
            Err(error) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak.upgrade() {
                        window.set_activity_summary(format!("Clean paused: {error}").into());
                        window.set_status_message("Duplicate cleanup must finish before Clean can continue.".into());
                    }
                });
                return;
            }
            Ok(_) => {}
        }
        let selected_uri = item.content_uri.clone();
        let result = android_bridge::export_identity_copy(&app, &item.content_uri, &item.display_name, &profile, remove_content_credentials);
        let mut post_trash_pending = 0usize;
        let mut post_trash_error = None;
        if let Ok(uri) = result.as_ref() {
            if uri != &selected_uri {
                let output_id = android_bridge::scan_gallery(&app).ok()
                    .and_then(|fresh| fresh.into_iter().find(|entry| &entry.content_uri == uri).map(|entry| entry.media_store_id));
                match output_id {
                    Some(output_id) => match android_duplicate_trash_preflight(&app, &HashSet::from([output_id]), None) {
                        Ok(count) => post_trash_pending = count,
                        Err(error) => post_trash_error = Some(error),
                    },
                    None => post_trash_error = Some("The new cleaned file could not be re-indexed for the final duplicate check.".into()),
                }
            }
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = weak.upgrade() {
                match result {
                    Ok(uri) if uri == selected_uri => {
                        window.set_activity_summary(format!("KEEP · {} already matches the selected clean profile. No extra copy was created.", item.display_name).into());
                        window.set_status_message("KEEP · this file is already clean. No duplicate output was created.".into());
                    }
                    Ok(uri) if post_trash_error.is_some() => {
                        let error = post_trash_error.unwrap_or_default();
                        window.set_activity_summary(format!("CLEANED · {uri} saved, but duplicate cleanup is incomplete: {error}").into());
                        window.set_status_message("CLEANED · copy verified; some exact duplicates still need attention.".into());
                    }
                    Ok(uri) => {
                        window.set_activity_summary(format!("CLEANED · {uri} saved · {post_trash_pending} exact duplicate copies awaiting Android Trash approval.").into());
                        window.set_status_message(format!("CLEANED · verified copy saved; {post_trash_pending} duplicates await system Trash approval. Original kept as a recovery copy.").into());
                    }
                    Err(error) => {
                        window.set_activity_summary(format!("NOT CLEANED · {error}. Original unchanged.").into());
                        window.set_status_kind("warning".into());
                        window.set_status_message(format!("NOT CLEANED · {error}").into());
                    }
                }
            }
        });
    });
}

#[cfg(target_os = "android")]
fn is_photo(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Photo | MediaKind::AnimatedImage | MediaKind::RawPhoto)
}

#[cfg(target_os = "android")]
fn wait_for_android_delete_result(
    app: &slint::android::AndroidApp,
    originals: &[String],
) -> bool {
    let Some(first_original) = originals.first() else {
        return false;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if android_bridge::open_media_file(app, first_original).is_err() {
            // A confirmation may be partially applied on Android. Keep polling
            // until every requested original is no longer readable, or the
            // bounded timeout expires. A partial deletion is never reported as
            // a completed batch replacement.
            if originals.iter().all(|uri| android_bridge::open_media_file(app, uri).is_err()) {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "android")]
fn is_cleaned_android(item: &MediaItem) -> bool {
    if item.state == MediaState::CleanedByMetaClean
        || item.display_name.to_ascii_lowercase().starts_with("cleaned-")
    {
        return true;
    }
    item.relative_path.as_deref().is_some_and(|path| {
        let normalized = path.replace('\\', "/").to_ascii_lowercase();
        normalized.split('/').collect::<Vec<_>>()
            .windows(2)
            .any(|parts| parts[0] == "metaclean" && parts[1] == "cleaned")
    })
}

#[cfg(target_os = "android")]
fn can_clean_android(item: &MediaItem) -> bool {
    if is_cleaned_android(item)
        || matches!(item.state, MediaState::Unsupported | MediaState::PermissionLost | MediaState::Error)
        || item.size_bytes == 0
        || item.size_bytes > crate::processing::max_rewrite_bytes()
    {
        return false;
    }
    let extension = item.extension.as_deref().unwrap_or("").to_ascii_lowercase();
    match item.kind {
        MediaKind::Video => {
            item.state != MediaState::NeedsReview
                && matches!(extension.as_str(), "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi")
        }
        MediaKind::Audio => matches!(extension.as_str(), "mp3" | "flac" | "wav" | "m4a" | "m4b"),
        MediaKind::Photo | MediaKind::AnimatedImage => matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif"),
        MediaKind::RawPhoto | MediaKind::Unknown => false,
    }
}
#[cfg(target_os = "android")]
fn rows_for(
    items: &[MediaItem],
    tab: &str,
    query: &str,
    selected: &HashSet<String>,
    thumbnails: &HashMap<String, crate::preview::Thumbnail>,
    limit: usize,
) -> (Vec<MediaRow>, usize) {
    let query = query.trim().to_ascii_lowercase();
    let mut filtered: Vec<&MediaItem> = items.iter()
        .filter(|item| match tab {
            "Videos" => item.kind == MediaKind::Video,
            "Audio" => item.kind == MediaKind::Audio,
            _ => is_photo(item.kind),
        })
        .filter(|item| query.is_empty()
            || item.display_name.to_ascii_lowercase().contains(&query)
            || item.relative_path.as_deref().is_some_and(|path| path.to_ascii_lowercase().contains(&query)))
        .collect();
    // Keep the gallery state order stable. Verified replacements are grouped
    // together first, then actionable files, review items and unsupported media.
    // This avoids old uncleaned originals being scattered by date sorting.
    filtered.sort_by_key(|item| match item.state {
        MediaState::CleanedByMetaClean => 0,
        MediaState::New if can_clean_android(item) => 1,
        MediaState::ReadyToClean => 1,
        MediaState::NeedsReview => 2,
        MediaState::HasMetadata => 3,
        MediaState::New | MediaState::Unsupported => 4,
        MediaState::PermissionLost => 5,
        MediaState::Error => 6,
    });
    let total = filtered.len();
    let rows = filtered.into_iter().take(limit.min(50_000))
        .map(|item| {
            let kind = match item.kind {
                MediaKind::Photo => "Photo",
                MediaKind::Video => "Video",
                MediaKind::Audio => "Audio",
                MediaKind::AnimatedImage => "Animated image",
                MediaKind::RawPhoto => "RAW photo",
                MediaKind::Unknown => "Unsupported",
            };
            let mime = item.mime_type.as_deref().unwrap_or("Unknown format");
            let thumbnail = thumbnails.get(&item.media_store_id).map(|thumbnail| {
                let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &thumbnail.rgba, thumbnail.width, thumbnail.height
                );
                slint::Image::from_rgba8(pixels)
            });
            let state = match item.state {
                MediaState::New if can_clean_android(item) => "READY",
                MediaState::New => "UNSUPPORTED",
                MediaState::NeedsReview => "REVIEW",
                MediaState::HasMetadata => "METADATA",
                MediaState::ReadyToClean => "READY",
                MediaState::CleanedByMetaClean => "CLEANED",
                MediaState::Unsupported => "UNSUPPORTED",
                MediaState::PermissionLost => "NO ACCESS",
                MediaState::Error => "ERROR",
            };
            MediaRow {
                media_id: item.media_store_id.clone().into(),
                display_name: item.display_name.clone().into(),
                media_kind: kind.into(),
                detail: {
                    let status_detail = match item.state {
                        MediaState::CleanedByMetaClean => "Verified replacement · originals are removed only after Android approval",
                        MediaState::NeedsReview => "Not ready · the media container needs review",
                        MediaState::Unsupported => "Not cleaned · this container is not supported by the safe cleaner",
                        MediaState::PermissionLost => "Not checked · Android media access is unavailable",
                        MediaState::Error => "Not cleaned · processing or verification failed; original retained",
                        MediaState::New if !can_clean_android(item) && item.size_bytes > crate::processing::max_rewrite_bytes() => "Not cleaned · file exceeds the safe rewrite limit",
                        MediaState::New if !can_clean_android(item) => "Not cleaned · this format is not supported yet",
                        _ => "",
                    };
                    format!(
                        "{} · {} · {}{}{}",
                        mime,
                        if item.size_bytes == 0 { "size to be verified".to_string() } else { format_bytes(item.size_bytes) },
                        item.relative_path.as_deref().unwrap_or("Media"),
                        if status_detail.is_empty() { "" } else { " · " },
                        status_detail
                    ).into()
                },
                state: state.into(),
                thumbnail: thumbnail.clone().unwrap_or_default(),
                has_thumbnail: thumbnail.is_some(),
                selected: selected.contains(&item.media_store_id),
                can_clean: can_clean_android(item),
            }
        })
        .collect();
    (rows, total)
}

#[cfg(target_os = "android")]
fn queue_android_gallery_previews(
    app: slint::android::AndroidApp,
    items: Vec<MediaItem>,
    tab: String,
    query: String,
    limit: usize,
    selected: Arc<Mutex<HashSet<String>>>,
    thumbnails: Arc<Mutex<HashMap<String, crate::preview::Thumbnail>>>,
    revision: Arc<AtomicU64>,
    weak: slint::Weak<MainWindow>,
) {
    let request_revision = revision.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        let normalized_query = query.trim().to_ascii_lowercase();
        let visible: Vec<MediaItem> = items.iter()
            .filter(|item| match tab.as_str() {
                "Videos" => item.kind == MediaKind::Video,
                "Audio" => item.kind == MediaKind::Audio,
                _ => is_photo(item.kind),
            })
            .filter(|item| normalized_query.is_empty()
                || item.display_name.to_ascii_lowercase().contains(&normalized_query)
                || item.relative_path.as_deref().is_some_and(|path| path.to_ascii_lowercase().contains(&normalized_query)))
            .take(limit.min(50_000))
            .cloned()
            .collect();
        for item in visible {
            if revision.load(Ordering::Relaxed) != request_revision { return; }
            if !is_photo(item.kind) { continue; }
            let loaded = thumbnails.lock().map(|cache| cache.contains_key(&item.media_store_id)).unwrap_or(true);
            if loaded { continue; }
            let Ok(file) = android_bridge::open_media_file(&app, &item.content_uri) else { continue; };
            let Ok(preview) = crate::preview::from_file(file) else { continue; };
            if let Ok(mut cache) = thumbnails.lock() {
                cache.insert(item.media_store_id.clone(), preview);
            }
        }
        if revision.load(Ordering::Relaxed) != request_revision { return; }
        let revision_for_ui = Arc::clone(&revision);
        let selected_for_ui = Arc::clone(&selected);
        let thumbnails_for_ui = Arc::clone(&thumbnails);
        let _ = slint::invoke_from_event_loop(move || {
            if revision_for_ui.load(Ordering::Relaxed) != request_revision { return; }
            if let Some(window) = weak.upgrade() {
                let selected_snapshot = selected_for_ui.lock().map(|saved| saved.clone()).unwrap_or_default();
                let thumbnail_snapshot = thumbnails_for_ui.lock().map(|saved| saved.clone()).unwrap_or_default();
                let (rows, total) = rows_for(&items, &tab, &query, &selected_snapshot, &thumbnail_snapshot, limit);
                window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                window.set_visible_media_count(rows.len() as i32);
                window.set_total_media_count(total as i32);
                window.set_status_message(format!("Loaded {} of {} {} · previews shown as they become available.", rows.len(), total, tab.to_ascii_lowercase()).into());
            }
        });
    });
}

#[cfg(target_os = "android")]
fn format_inspection_summary(
    report: &metadata::MetadataReport,
    sha256: &str,
    bytes: u64,
) -> (String, String) {
    let mut categories = Vec::<&str>::new();
    let add = |items: &mut Vec<&str>, label: &'static str| {
        if !items.contains(&label) { items.push(label); }
    };

    for finding in &report.findings {
        let group = finding.group.to_ascii_lowercase();
        let key = finding.key.to_ascii_lowercase();
        if group.contains("camera") || group.contains("lens") {
            add(&mut categories, "Camera and lens details");
        }
        if group.contains("creator") || group.contains("owner") || group.contains("copyright")
            || key.contains("artist") || key.contains("owner") || key.contains("copyright")
        {
            add(&mut categories, "Names and creator details");
        }
        if group.contains("software") || group.contains("social platform") || group.contains("social identifier") {
            add(&mut categories, "Editing app and social app details");
        }
        if group.contains("capture time") || group.contains("description") || group.contains("image identifier")
            || group.contains("xmp") || group.contains("iptc") || group.contains("comment")
            || group.contains("document properties") || group.contains("document information")
        {
            add(&mut categories, "Dates, descriptions and tags");
        }
        if group.contains("audio") || group.contains("flac") || group.contains("ogg") || group.contains("wav info") {
            add(&mut categories, "Music tags");
        }
        if finding.content_credentials || group.contains("content credentials") {
            add(&mut categories, "Proof-of-origin details");
        }
        if group.contains("document") || group.contains("pdf") || group.contains("ooxml") {
            add(&mut categories, "Document details");
        }
    }

    let overview = if categories.is_empty() {
        format!(
            "{} · {}
No supported details were found by this check. Some hidden or unsupported details may still remain.",
            report.format,
            format_bytes(bytes)
        )
    } else {
        format!(
            "{} · {}
Found: {}",
            report.format,
            format_bytes(bytes),
            categories.join(" · ")
        )
    };

    let mut details = vec![
        format!("File type: {}", report.format),
        format!("File size: {}", format_bytes(bytes)),
        format!("SHA-256: {sha256}"),
        format!("{} detected entries", report.findings.len()),
    ];
    let social_markers: Vec<String> = report.findings.iter()
        .filter(|finding| finding.group == "Social platform metadata")
        .map(|finding| finding.key.trim_end_matches(" app marker").to_string())
        .collect();
    if !social_markers.is_empty() {
        details.push(format!("Embedded app markers: {}", social_markers.join(", ")));
        details.push("These are app names found in file details only. They do not prove upload history or account ownership.".into());
    }
    for finding in report.findings.iter().take(20) {
        let value: String = finding.value.chars().take(160).collect();
        details.push(format!("{} · {}: {}", finding.group, finding.key, value));
        for evidence in finding.ai_evidence.iter().take(3) {
            details.push(format!("Creation clue · {} · {:?}", evidence.label, evidence.confidence));
        }
    }
    let ai_count = report.findings.iter().map(|finding| finding.ai_evidence.len()).sum::<usize>();
    if ai_count > 0 {
        details.push(format!("{ai_count} possible AI-creation clues found in embedded details."));
    }
    if report.findings.iter().any(|finding| finding.content_credentials) {
        details.push("Proof-of-origin information was found. Removing it is optional.".into());
    }
    (overview, details.join("
"))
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
