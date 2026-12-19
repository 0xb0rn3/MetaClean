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
    let saved_profile: Arc<Mutex<Option<identity::IdentityProfile>>> = Arc::new(Mutex::new(None));
    #[cfg(feature = "lan")]
    let lan_host: Arc<Mutex<Option<lan::HostHandle>>> = Arc::new(Mutex::new(None));
    refresh_android_profile_names(&window);
    window.set_source_action_label("Grant gallery access".into());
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
        let saved_profile = Arc::clone(&saved_profile);
        let settings = Arc::clone(&settings);
        let settings_path = settings_path.clone();
        #[cfg(feature = "lan")]
        let lan_host = Arc::clone(&lan_host);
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
                            let rows = rows_for(&scanned, "Photos", "");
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
                                    window.set_has_selection(false);
                                    window.set_can_delete_selected(false);
                                    window.set_can_clean_selected(false);
                                    window.set_can_edit_identity(false);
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
                let rows = rows_for(&scanned, &tab, &query);
                window.set_active_tab(tab.clone().into());
                window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                window.set_status_message(if query.trim().is_empty() {
                    format!("Showing {} {}", rows.len(), tab.to_ascii_lowercase())
                } else {
                    format!("{} matches for '{}'", rows.len(), query.trim())
                }.into());
            }
            "select-media" => {
                let Some(window) = weak_window.upgrade() else { return; };
                let selected_id = window.get_selected_media_id().to_string();
                let selected_name = window.get_selected_media_name().to_string();
                window.set_has_selection(true);
                window.set_status_message(format!("Inspecting {selected_name}…").into());
                window.set_inspection_summary("Opening the selected MediaStore item and checking its embedded metadata…".into());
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
                window.set_can_clean_selected(matches!(
                    extension.as_str(),
                    "jpg" | "jpeg" | "png" | "webp" | "mp4" | "mov" | "m4v" | "mp3" | "flac" | "wav"
                ));
                window.set_can_edit_identity(matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp"));

                let app_for_inspection = bridge_app.clone();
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
                                    let summary = format_inspection_summary(&report, &sha256, bytes);
                                    let count = report.findings.len();
                                    let status = format!("Inspection complete · {count} metadata findings");
                                    window.set_inspection_summary(summary.into());
                                    if let Some(thumbnail) = preview {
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
                    "Content Credentials will be removed from supported outputs. Provenance will be lost.".into()
                } else {
                    "Content Credentials will be preserved.".into()
                });
            }
            "clean-copy" => {
                let Some(window) = weak_window.upgrade() else { return; };
                if !window.get_can_clean_selected() {
                    window.set_status_message("This format is currently inspection-only. The source was not changed.".into());
                    return;
                }
                let selected_id = window.get_selected_media_id().to_string();
                let Some(item) = items.lock().ok().and_then(|saved| saved.iter().find(|item| item.media_store_id == selected_id).cloned()) else {
                    window.set_status_message("The selected gallery item is no longer available. Scan again.".into());
                    return;
                };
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
                window.set_activity_summary(format!("Cleaning {} into a separate verified copy…", item.display_name).into());
                window.set_status_message("Preparing a verified cleaned copy. The source is read-only…".into());
                let app = bridge_app.clone();
                let items_after = Arc::clone(&items);
                let settings_for_clean = Arc::clone(&settings);
                let weak = weak_window.clone();
                std::thread::spawn(move || {
                    let result = android_bridge::export_clean_copy(
                        &app,
                        &item.content_uri,
                        &item.display_name,
                        remove_c2pa,
                    );
                    let notifications_enabled = settings_for_clean.lock()
                        .map(|value| value.notifications_enabled).unwrap_or(false);
                    if notifications_enabled {
                        if let Ok((_, removed, bytes)) = result.as_ref() {
                            android_bridge::post_notification(
                                &app,
                                "MetaClean · verified copy created".into(),
                                format!("{} bytes · {} metadata segments removed. Original unchanged.", bytes, removed),
                            );
                        }
                    }
                    let refreshed = if result.is_ok() {
                        android_bridge::scan_gallery(&app).ok()
                    } else { None };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak.upgrade() {
                            match result {
                                Ok((uri, removed, bytes)) => {
                                    if let Some(scanned) = refreshed {
                                        let photos = scanned.iter().filter(|entry| is_photo(entry.kind)).count();
                                        let videos = scanned.iter().filter(|entry| entry.kind == MediaKind::Video).count();
                                        let tab = window.get_active_tab().to_string();
                                        let query = window.get_search_query().to_string();
                                        let rows = rows_for(&scanned, &tab, &query);
                                        if let Ok(mut saved) = items_after.lock() { *saved = scanned; }
                                        window.set_photo_count(photos.to_string().into());
                                        window.set_video_count(videos.to_string().into());
                                        window.set_media_items(slint::ModelRc::from(rows.as_slice()));
                                    }
                                    let previous = window.get_clean_count().parse::<u64>().unwrap_or(0);
                                    window.set_clean_count(previous.saturating_add(1).to_string().into());
                                    window.set_inspection_summary(format!(
                                        "Verified cleaned copy published: {uri}\n{} bytes · {} metadata segments removed. Original unchanged.",
                                        format_bytes(bytes), removed
                                    ).into());
                                    window.set_activity_summary(format!("Cleaned copy saved: {uri} · {} bytes · {} metadata segments removed. Original unchanged.", format_bytes(bytes), removed).into());
                                    window.set_status_message("Verified gallery copy created. The original was not modified.".into());
                                    window.set_can_delete_selected(false);
                                }
                                Err(error) => {
                                    window.set_inspection_summary(error.clone().into());
                                    window.set_activity_summary(format!("Clean operation failed: {error}. Original unchanged.").into());
                                    window.set_status_message(format!("Clean copy was not published: {error}").into());
                                    window.set_can_delete_selected(false);
                                }
                            }
                        }
                    });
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
                if let Ok(mut current) = saved_profile.lock() {
                    *current = Some(profile.clone());
                }
                export_android_identity_copy(bridge_app.clone(), item, profile, weak_window.clone());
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
                populate_android_profile_controls(&window, &profile);
                if let Ok(mut current) = saved_profile.lock() {
                    *current = Some(profile.clone());
                }
                export_android_identity_copy(bridge_app.clone(), item, profile, weak_window.clone());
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
                        window.set_status_message(format!("Saved private identity profile '{}'.", profile.name).into());
                    }
                    Err(error) => window.set_status_message(format!("Profile could not be saved: {error}").into()),
                }
            }
            "identity-refresh-profiles" => {
                if let Some(window) = weak_window.upgrade() {
                    refresh_android_profile_names(&window);
                    window.set_status_message("Saved identity profiles refreshed.".into());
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
                        window.set_status_message(format!("Loaded identity profile '{}'.", profile.name).into());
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
                export_android_identity_copy(bridge_app.clone(), item, profile, weak_window.clone());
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
                let scanned = items.lock().map(|items| items.clone()).unwrap_or_default();
                let weak = weak_window.clone();
                let app_for_duplicates = bridge_app.clone();
                let workers = std::thread::available_parallelism()
                    .map(usize::from)
                    .unwrap_or(2)
                    .clamp(1, 8)
                    .min(scanned.len().max(1));
                if let Some(window) = weak_window.upgrade() {
                    window.set_activity_summary(format!("Running exact duplicate review for {} indexed items…", scanned.len()).into());
                    window.set_status_message(format!(
                        "Hashing {} files with up to {} workers… originals remain untouched.",
                        scanned.len(), workers
                    ).into());
                }
                std::thread::spawn(move || {
                    use std::sync::atomic::{AtomicUsize, Ordering};
                    let next_index = AtomicUsize::new(0);
                    let hashed = Mutex::new(Vec::new());
                    std::thread::scope(|scope| {
                        for _ in 0..workers {
                            let app = app_for_duplicates.clone();
                            let next_index = &next_index;
                            let hashed = &hashed;
                            let scanned = &scanned;
                            scope.spawn(move || {
                                loop {
                                    let index = next_index.fetch_add(1, Ordering::Relaxed);
                                    let Some(item) = scanned.get(index) else { break; };
                                    let Ok(file) = android_bridge::open_media_file(&app, &item.content_uri) else { continue; };
                                    let Ok(digest) = hash::sha256_reader(file) else { continue; };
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
                    let hashed = hashed.into_inner().unwrap_or_default();
                    let grouped = duplicates::exact_groups(hashed);
                    let reclaimable = grouped.iter().map(|group| group.reclaimable_bytes).sum::<u64>();
                    let summary = if grouped.is_empty() {
                        format!("{} accessible files hashed with {} workers. No exact duplicate groups found.", scanned.len(), workers)
                    } else {
                        format!(
                            "{} exact duplicate groups · {} potentially reclaimable. No files were deleted. Review each group before removing anything.",
                            grouped.len(), format_bytes(reclaimable)
                        )
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(window) = weak.upgrade() {
                            window.set_activity_summary(summary.into());
                            window.set_status_message(format!("Exact duplicate scan complete · {workers} workers · originals untouched.").into());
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
                        "This device's gallery access is permission-scoped.\nIdentity profiles are stored in app-private files.\nPer-file rewrite limit: {}.",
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
        "Preserve" => identity::FieldPolicy::Preserve,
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
        identity::FieldPolicy::Preserve => "Preserve",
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
    weak: slint::Weak<MainWindow>,
) {
    if let Some(window) = weak.upgrade() {
        window.set_status_message(format!("Applying '{}' to a new gallery copy…", profile.name).into());
    }
    std::thread::spawn(move || {
        let result = android_bridge::export_identity_copy(&app, &item.content_uri, &item.display_name, &profile);
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = weak.upgrade() {
                match result {
                    Ok(uri) => {
                        window.set_activity_summary(format!("Identity-profile copy saved: {uri}. Original unchanged.").into());
                        window.set_status_message(format!(
                            "Verified identity copy saved to Pictures/MetaClean · {}. Original unchanged; scan again to index the export.",
                            uri
                        ).into());
                    }
                    Err(error) => {
                        window.set_activity_summary(format!("Identity-profile export failed: {error}. Original unchanged.").into());
                        window.set_status_message(format!("Identity export failed: {error}").into());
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
fn rows_for(items: &[MediaItem], tab: &str, query: &str) -> Vec<MediaRow> {
    let query = query.trim().to_ascii_lowercase();
    items.iter()
        .filter(|item| match tab {
            "Videos" => item.kind == MediaKind::Video,
            "Audio" => item.kind == MediaKind::Audio,
            _ => is_photo(item.kind),
        })
        .filter(|item| query.is_empty()
            || item.display_name.to_ascii_lowercase().contains(&query)
            || item.relative_path.as_deref().is_some_and(|path| path.to_ascii_lowercase().contains(&query)))
        .take(100)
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
    let social_markers: Vec<String> = report.findings.iter()
        .filter(|finding| finding.group == "Social platform metadata")
        .map(|finding| finding.key.trim_end_matches(" app marker").to_string())
        .collect();
    if !social_markers.is_empty() {
        lines.push(format!("Embedded social-app markers: {}", social_markers.join(", ")));
        lines.push("These are signatures found in file metadata only; they do not prove upload history, account identity, or platform-side detection.".to_string());
        lines.push("Metadata cleanup is supported for JPEG, PNG, WebP and supported MP4/MOV containers. HEIF/HEIC/AVIF remain inspect-only in this build.".to_string());
    }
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
