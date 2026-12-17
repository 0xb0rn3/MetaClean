pub mod ai_metadata;
#[cfg(target_os = "android")]
pub mod android_bridge;
pub mod clean;
pub mod containers;
pub mod media;
pub mod hash;
pub mod duplicates;
pub mod receipt;
pub mod metadata;

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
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

    let weak_window = window.as_weak();
    window.on_action(move |action| {
        if let Some(window) = weak_window.upgrade() {
            match action.as_str() {
                "grant-media-access" => window.set_status_message("Android gallery permission bridge is being initialized".into()),
                "scan" => window.set_status_message("MediaStore scanner is being initialized".into()),
                "delete-confirmed" => window.set_status_message("Hold confirmed. No media is selected yet; deletion stays unavailable until a verified item is selected.".into()),
                "Gallery" | "Photos" | "Videos" => {},
                "Activity" | "LAN" | "Settings" => window.set_status_message(format!("{action} screen is being initialized").into()),
                _ => {},
            }
        }
    });

    if let Err(error) = window.run() {
        log_android_startup_error(&format!("MetaClean UI stopped: {error}"));
    }
}

slint::include_modules!();

#[cfg(target_os = "android")]
fn log_android_startup_error(message: &str) {
    eprintln!("{message}");
}
