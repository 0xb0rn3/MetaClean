use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::FromRawFd;
use std::path::Path;

use memmap2::MmapOptions;

use jni::{
    Env,
    objects::{JObject, JString, JValue},
    refs::Global,
    sys::jobject,
    vm::JavaVM,
};
use slint::android::AndroidApp;

use crate::media::{MediaItem, MediaKind, MediaState};
use crate::identity::IdentityProfile;

const PERMISSION_GRANTED: i32 = 0;
const REQUEST_MEDIA_PERMISSION_CODE: i32 = 4403;
const REQUEST_DELETE_MEDIA_CODE: i32 = 4404;
const REQUEST_TRASH_MEDIA_CODE: i32 = 4406;
const REQUEST_NOTIFICATION_PERMISSION_CODE: i32 = 4405;
const MAX_GALLERY_ITEMS: usize = 50_000;

/// Open a token-protected local upload URL in Android's default browser.
/// The launch is dispatched on the Java UI thread, as required by Android.
pub fn open_external_url(app: &AndroidApp, url: String) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        eprintln!("MetaClean refused to open a non-web LAN address.");
        return;
    }
    let task_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = with_activity(&task_app, |env, activity| {
            let url_string = env.new_string(&url)?;
            let uri = env.call_static_method(
                jni::jni_str!("android/net/Uri"),
                jni::jni_str!("parse"),
                jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&url_string)],
            )?.l()?;
            let action = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object(
                jni::jni_str!("android/content/Intent"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&action)],
            )?;
            env.call_method(
                &intent,
                jni::jni_str!("setData"),
                jni::jni_sig!("(Landroid/net/Uri;)Landroid/content/Intent;"),
                &[JValue::Object(&uri)],
            )?;
            env.call_method(
                activity,
                jni::jni_str!("startActivity"),
                jni::jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&intent)],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            eprintln!("MetaClean could not open the private LAN link: {error}");
        }
    }));
}

/// Copy the selected private LAN URL using Android's system clipboard.
pub fn copy_text_to_clipboard(app: &AndroidApp, text: String) {
    let task_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = with_activity(&task_app, |env, activity| {
            let service = env.new_string("clipboard")?;
            let manager = env.call_method(
                activity,
                jni::jni_str!("getSystemService"),
                jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?.l()?;
            let label = env.new_string("MetaClean private upload link")?;
            let value = env.new_string(&text)?;
            let clip = env.call_static_method(
                jni::jni_str!("android/content/ClipData"),
                jni::jni_str!("newPlainText"),
                jni::jni_sig!("(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"),
                &[JValue::Object(&label), JValue::Object(&value)],
            )?.l()?;
            env.call_method(
                &manager,
                jni::jni_str!("setPrimaryClip"),
                jni::jni_sig!("(Landroid/content/ClipData;)V"),
                &[JValue::Object(&clip)],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            eprintln!("MetaClean could not copy the private LAN link: {error}");
        }
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalleryAccess {
    pub images: bool,
    pub videos: bool,
    pub audio: bool,
    pub selected_media: bool,
}

impl GalleryAccess {
    pub fn can_read_any(&self) -> bool {
        self.images || self.videos || self.audio || self.selected_media
    }

    pub fn is_full(&self) -> bool {
        self.images && self.videos && self.audio
    }
}

/// Request only the media permissions that apply to the current Android release.
/// Android 14+ can grant selected-media access without granting the full library.
pub fn request_gallery_permissions(app: AndroidApp) {
    let task_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = with_activity(&task_app, |env, activity| {
            let sdk = sdk_version(env)?;
            let permissions: &[&str] = if sdk >= 34 {
                &[
                    "android.permission.READ_MEDIA_IMAGES",
                    "android.permission.READ_MEDIA_VIDEO",
                    "android.permission.READ_MEDIA_AUDIO",
                    "android.permission.READ_MEDIA_VISUAL_USER_SELECTED",
                ]
            } else if sdk >= 33 {
                &[
                    "android.permission.READ_MEDIA_IMAGES",
                    "android.permission.READ_MEDIA_VIDEO",
                    "android.permission.READ_MEDIA_AUDIO",
                ]
            } else {
                &["android.permission.READ_EXTERNAL_STORAGE"]
            };

            let array = env.new_object_array(
                permissions.len() as i32,
                jni::jni_str!("java/lang/String"),
                JObject::null(),
            )?;

            for (index, permission) in permissions.iter().enumerate() {
                let value = env.new_string(permission)?;
                env.set_object_array_element(&array, index, &value)?;
            }

            env.call_method(
                activity,
                jni::jni_str!("requestPermissions"), jni::jni_sig!("([Ljava/lang/String;I)V"),
                &[
                    JValue::Object(&array),
                    JValue::Int(REQUEST_MEDIA_PERMISSION_CODE),
                ],
            )?;
            Ok(())
        });

        if let Err(error) = result {
            eprintln!("MetaClean could not open the Android media permission prompt: {error}");
        }
    }));
}

/// Open Android's app-details screen so users can change full or selected
/// photo/video access after the initial permission choice has already been made.
pub fn open_app_permission_settings(app: AndroidApp) {
    let task_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = with_activity(&task_app, |env, activity| {
            let action = env.new_string("android.settings.APPLICATION_DETAILS_SETTINGS")?;
            let intent = env.new_object(
                jni::jni_str!("android/content/Intent"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&action)],
            )?;
            let package_name = env.call_method(
                activity,
                jni::jni_str!("getPackageName"),
                jni::jni_sig!("()Ljava/lang/String;"),
                &[],
            )?.l()?;
            let scheme = env.new_string("package")?;
            let uri = env.call_static_method(
                jni::jni_str!("android/net/Uri"),
                jni::jni_str!("fromParts"),
                jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Landroid/net/Uri;"),
                &[
                    JValue::Object(&scheme),
                    JValue::Object(&package_name),
                    JValue::Object(&JObject::null()),
                ],
            )?.l()?;
            env.call_method(
                &intent,
                jni::jni_str!("setData"),
                jni::jni_sig!("(Landroid/net/Uri;)Landroid/content/Intent;"),
                &[JValue::Object(&uri)],
            )?;
            env.call_method(
                activity,
                jni::jni_str!("startActivity"),
                jni::jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&intent)],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            eprintln!("MetaClean could not open Android app permission settings: {error}");
        }
    }));
}

/// Request Android 13+ notification permission after the user explicitly enables
/// completion notifications in MetaClean settings.
pub fn request_notification_permission(app: AndroidApp) {
    let task_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = with_activity(&task_app, |env, activity| {
            let sdk = sdk_version(env)?;
            if sdk < 33 || has_permission(env, activity, "android.permission.POST_NOTIFICATIONS")? {
                return Ok(());
            }
            let array = env.new_object_array(1, jni::jni_str!("java/lang/String"), JObject::null())?;
            let permission = env.new_string("android.permission.POST_NOTIFICATIONS")?;
            env.set_object_array_element(&array, 0, &permission)?;
            env.call_method(
                activity,
                jni::jni_str!("requestPermissions"),
                jni::jni_sig!("([Ljava/lang/String;I)V"),
                &[
                    JValue::Object(&array),
                    JValue::Int(REQUEST_NOTIFICATION_PERMISSION_CODE),
                ],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            eprintln!("MetaClean could not open Android notification permission prompt: {error}");
        }
    }));
}

/// Queue a native Android notification on the Java main thread. Android 13+
/// notifications are sent only after POST_NOTIFICATIONS has been granted.
pub fn post_notification(app: &AndroidApp, title: String, body: String) {
    let task_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = with_activity(&task_app, |env, activity| {
            let sdk = sdk_version(env)?;
            if sdk >= 33 && !has_permission(env, activity, "android.permission.POST_NOTIFICATIONS")? {
                return Ok(false);
            }

            let service_name = env.new_string("notification")?;
            let manager = env.call_method(
                activity,
                jni::jni_str!("getSystemService"),
                jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service_name)],
            )?.l()?;
            let channel_id = env.new_string("metaclean-operations")?;
            if sdk >= 26 {
                let channel_name = env.new_string("MetaClean operations")?;
                let channel = env.new_object(
                    jni::jni_str!("android/app/NotificationChannel"),
                    jni::jni_sig!("(Ljava/lang/String;Ljava/lang/CharSequence;I)V"),
                    &[
                        JValue::Object(&channel_id),
                        JValue::Object(&channel_name),
                        JValue::Int(3),
                    ],
                )?;
                env.call_method(
                    &manager,
                    jni::jni_str!("createNotificationChannel"),
                    jni::jni_sig!("(Landroid/app/NotificationChannel;)V"),
                    &[JValue::Object(&channel)],
                )?;
            }
            let builder = env.new_object(
                jni::jni_str!("android/app/Notification$Builder"),
                jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
                &[JValue::Object(activity), JValue::Object(&channel_id)],
            )?;
            let title_string = env.new_string(&title)?;
            let body_string = env.new_string(&body)?;
            env.call_method(
                &builder,
                jni::jni_str!("setContentTitle"),
                jni::jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;"),
                &[JValue::Object(&title_string)],
            )?;
            env.call_method(
                &builder,
                jni::jni_str!("setContentText"),
                jni::jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;"),
                &[JValue::Object(&body_string)],
            )?;
            env.call_method(
                &builder,
                jni::jni_str!("setSmallIcon"),
                jni::jni_sig!("(I)Landroid/app/Notification$Builder;"),
                &[JValue::Int(17301659)], // android.R.drawable.ic_dialog_info
            )?;
            env.call_method(
                &builder,
                jni::jni_str!("setAutoCancel"),
                jni::jni_sig!("(Z)Landroid/app/Notification$Builder;"),
                &[JValue::Bool(true)],
            )?;
            let notification = env.call_method(
                &builder,
                jni::jni_str!("build"),
                jni::jni_sig!("()Landroid/app/Notification;"),
                &[],
            )?.l()?;
            let tag = env.new_string("metaclean")?;
            env.call_method(
                &manager,
                jni::jni_str!("notify"),
                jni::jni_sig!("(Ljava/lang/String;ILandroid/app/Notification;)V"),
                &[JValue::Object(&tag), JValue::Int(1), JValue::Object(&notification)],
            )?;
            Ok(true)
        });
        match result {
            Ok(true) => {}
            Ok(false) => eprintln!("MetaClean notification skipped because notification permission is not granted."),
            Err(error) => eprintln!("MetaClean Android notification failed: {error}"),
        }
    }));
}

/// Report full and selected-media access separately. Android's MediaStore query
/// will return only rows visible under the current permission grant.
pub fn gallery_access(app: &AndroidApp) -> Result<GalleryAccess, String> {
    with_activity(app, |env, activity| {
        let sdk = sdk_version(env)?;
        gallery_access_from_env(env, activity, sdk)
    }).map_err(|e| e.to_string())
}

/// Open one MediaStore content URI as an owned read-only file descriptor.
/// The URI must belong to the external image/video collections returned by
/// scan_gallery. File data is streamed or memory-mapped by the Rust engine.
pub fn open_media_file(app: &AndroidApp, content_uri: &str) -> Result<File, String> {
    let is_image = content_uri.starts_with("content://media/external/images/media/");
    let is_video = content_uri.starts_with("content://media/external/video/media/");
    let is_audio = content_uri.starts_with("content://media/external/audio/media/");
    if !is_image && !is_video && !is_audio {
        return Err("Only scanned MediaStore image/video/audio items can be opened.".to_string());
    }

    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"), jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uri_string = env.new_string(content_uri)?;
        let uri = env.call_static_method(
            jni::jni_str!("android/net/Uri"), jni::jni_str!("parse"), jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&uri_string)],
        )?.l()?;
        let mode = env.new_string("r")?;
        let descriptor = env.call_method(
            &resolver,
            jni::jni_str!("openFileDescriptor"), jni::jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"),
            &[JValue::Object(&uri), JValue::Object(&mode)],
        )?.l()?;

        if descriptor.is_null() {
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }

        let raw_fd = env.call_method(&descriptor, jni::jni_str!("detachFd"), jni::jni_sig!("()I"), &[])?.i()?;
        if raw_fd < 0 {
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }

        // SAFETY: ParcelFileDescriptor.detachFd() transfers ownership of this
        // descriptor to native code. File closes it exactly once on drop.
        Ok(unsafe { File::from_raw_fd(raw_fd) })
    }).map_err(|error| error.to_string())
}

/// Decode five presentation-time frames directly from an Android MediaStore URI.
/// The platform MediaMetadataRetriever uses the codecs installed on the device;
/// no video copy, network request, or third-party decoder binary is needed.
pub fn decode_video_samples(
    app: &AndroidApp,
    content_uri: &str,
) -> Result<crate::video::decoder::DecodedVideo, String> {
    if !content_uri.starts_with("content://media/external/video/media/") {
        return Err("Only scanned MediaStore video items can be decoded.".into());
    }

    with_activity(app, |env, activity| {
        let retriever = env.new_object(
            jni::jni_str!("android/media/MediaMetadataRetriever"),
            jni::jni_sig!("()V"),
            &[],
        )?;
        let decode_result = (|| -> jni::errors::Result<crate::video::decoder::DecodedVideo> {
            let uri_string = env.new_string(content_uri)?;
            let uri = env.call_static_method(
                jni::jni_str!("android/net/Uri"),
                jni::jni_str!("parse"),
                jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&uri_string)],
            )?.l()?;
            env.call_method(
                &retriever,
                jni::jni_str!("setDataSource"),
                jni::jni_sig!("(Landroid/content/Context;Landroid/net/Uri;)V"),
                &[JValue::Object(activity), JValue::Object(&uri)],
            )?;

            let duration_object = env.call_method(
                &retriever,
                jni::jni_str!("extractMetadata"),
                jni::jni_sig!("(I)Ljava/lang/String;"),
                &[JValue::Int(9)], // MediaMetadataRetriever.METADATA_KEY_DURATION
            )?.l()?;
            if duration_object.is_null() {
                return Err(jni::errors::Error::NullPtr("Video duration metadata is unavailable"));
            }
            let duration_text = env.as_cast::<JString>(&duration_object)?.to_string();
            let duration_ms = duration_text.parse::<u64>()
                .map_err(|_| jni::errors::Error::NullPtr("Video duration metadata is invalid"))?;
            if duration_ms == 0 {
                return Err(jni::errors::Error::NullPtr("Video duration is zero"));
            }

            let rotation_object = env.call_method(
                &retriever,
                jni::jni_str!("extractMetadata"),
                jni::jni_sig!("(I)Ljava/lang/String;"),
                &[JValue::Int(24)], // MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION
            )?.l()?;
            let rotation_degrees = if rotation_object.is_null() {
                0
            } else {
                let value = env.as_cast::<JString>(&rotation_object)?.to_string();
                value.parse::<u16>().unwrap_or(0)
            };
            if !matches!(rotation_degrees, 0 | 90 | 180 | 270) {
                return Err(jni::errors::Error::NullPtr("Video rotation metadata is invalid"));
            }

            let mut frames = Vec::with_capacity(crate::dedup::FRAME_SAMPLE_POINTS.len());
            for position in crate::dedup::FRAME_SAMPLE_POINTS {
                let time_us = (duration_ms as u128)
                    .saturating_mul(1_000)
                    .saturating_mul(u128::from(position))
                    .saturating_div(100)
                    .min(i64::MAX as u128) as i64;
                let pixels = env.with_local_frame(32, |frame_env| {
                    let bitmap = frame_env.call_method(
                        &retriever,
                        jni::jni_str!("getFrameAtTime"),
                        jni::jni_sig!("(JI)Landroid/graphics/Bitmap;"),
                        &[JValue::Long(time_us), JValue::Int(3)], // OPTION_CLOSEST
                    )?.l()?;
                    if bitmap.is_null() {
                        return Err(jni::errors::Error::NullPtr("A representative video frame could not be decoded"));
                    }

                    let scaled = frame_env.call_static_method(
                        jni::jni_str!("android/graphics/Bitmap"),
                        jni::jni_str!("createScaledBitmap"),
                        jni::jni_sig!("(Landroid/graphics/Bitmap;IIZ)Landroid/graphics/Bitmap;"),
                        &[
                            JValue::Object(&bitmap),
                            JValue::Int(crate::video::decoder::FRAME_WIDTH as i32),
                            JValue::Int(crate::video::decoder::FRAME_HEIGHT as i32),
                            JValue::Bool(true),
                        ],
                    )?.l()?;
                    if scaled.is_null() {
                        return Err(jni::errors::Error::NullPtr("Android could not scale a decoded video frame"));
                    }

                    let stream = frame_env.new_object(
                        jni::jni_str!("java/io/ByteArrayOutputStream"),
                        jni::jni_sig!("()V"),
                        &[],
                    )?;
                    let png = frame_env.get_static_field(
                        jni::jni_str!("android/graphics/Bitmap$CompressFormat"),
                        jni::jni_str!("PNG"),
                        jni::jni_sig!("Landroid/graphics/Bitmap$CompressFormat;"),
                    )?.l()?;
                    let compressed = frame_env.call_method(
                        &scaled,
                        jni::jni_str!("compress"),
                        jni::jni_sig!("(Landroid/graphics/Bitmap$CompressFormat;ILjava/io/OutputStream;)Z"),
                        &[JValue::Object(&png), JValue::Int(100), JValue::Object(&stream)],
                    )?.z()?;
                    if !compressed {
                        return Err(jni::errors::Error::NullPtr("Android could not encode a decoded video frame"));
                    }
                    let bytes_object = frame_env.call_method(
                        &stream,
                        jni::jni_str!("toByteArray"),
                        jni::jni_sig!("()[B"),
                        &[],
                    )?.l()?;
                    let bytes_array = frame_env.as_cast::<jni::objects::JByteArray>(&bytes_object)?;
                    let bytes = frame_env.convert_byte_array(bytes_array)?;
                    image::load_from_memory(&bytes)
                        .map(|image| image.to_luma8())
                        .map_err(|_| jni::errors::Error::NullPtr("Android returned an invalid decoded frame"))
                })?;
                frames.push(crate::dedup::DecodedFrame {
                    position_percent: position,
                    pixels,
                });
            }

            Ok(crate::video::decoder::DecodedVideo {
                duration_ms,
                rotation_degrees,
                frames,
            })
        })();
        let release_result = env.call_method(
            &retriever,
            jni::jni_str!("release"),
            jni::jni_sig!("()V"),
            &[],
        );
        let decoded = decode_result?;
        release_result?;
        Ok(decoded)
    }).map_err(|error| format!("Android video decoder: {error}"))
}

fn values_put_string(
    env: &mut Env<'_>,
    values: &JObject<'_>,
    key: &str,
    value: &str,
) -> jni::errors::Result<()> {
    let key = env.new_string(key)?;
    let value = env.new_string(value)?;
    env.call_method(
        values,
        jni::jni_str!("put"), jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
        &[JValue::Object(&key), JValue::Object(&value)],
    )?;
    Ok(())
}

fn values_put_int(
    env: &mut Env<'_>,
    values: &JObject<'_>,
    key: &str,
    value: i32,
) -> jni::errors::Result<()> {
    let key = env.new_string(key)?;
    let value = env.call_static_method(
        jni::jni_str!("java/lang/Integer"), jni::jni_str!("valueOf"), jni::jni_sig!("(I)Ljava/lang/Integer;"),
        &[JValue::Int(value)],
    )?.l()?;
    env.call_method(
        values,
        jni::jni_str!("put"), jni::jni_sig!("(Ljava/lang/String;Ljava/lang/Integer;)V"),
        &[JValue::Object(&key), JValue::Object(&value)],
    )?;
    Ok(())
}

/// Insert a new, private pending MediaStore image item and transfer its writable
/// descriptor to Rust. Android 10+ owns publication via IS_PENDING; the original
/// gallery item is never opened for writing.
fn insert_pending_media(
    app: &AndroidApp,
    collection_uri: &str,
    relative_path: &str,
    display_name: &str,
    mime_type: &str,
) -> Result<(String, i32), String> {
    let sdk = with_activity(app, |env, _activity| sdk_version(env))
        .map_err(|error| error.to_string())?;
    if sdk < 29 {
        return Err("Identity export currently requires Android 10 or newer. The original file was not changed.".into());
    }
    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"), jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let collection_string = env.new_string(collection_uri)?;
        let collection = env.call_static_method(
            jni::jni_str!("android/net/Uri"), jni::jni_str!("parse"), jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&collection_string)],
        )?.l()?;
        let values = env.new_object(jni::jni_str!("android/content/ContentValues"), jni::jni_sig!("()V"), &[])?;
        values_put_string(env, &values, "_display_name", display_name)?;
        values_put_string(env, &values, "mime_type", mime_type)?;
        values_put_string(env, &values, "relative_path", relative_path)?;
        values_put_int(env, &values, "is_pending", 1)?;
        let uri = env.call_method(
            &resolver,
            jni::jni_str!("insert"), jni::jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;"),
            &[JValue::Object(&collection), JValue::Object(&values)],
        )?.l()?;
        if uri.is_null() {
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }
        let uri_text_object = env.call_method(&uri, jni::jni_str!("toString"), jni::jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        let uri_text = env.as_cast::<JString>(&uri_text_object)?.to_string();
        let mode = env.new_string("w")?;
        let descriptor = env.call_method(
            &resolver,
            jni::jni_str!("openFileDescriptor"), jni::jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"),
            &[JValue::Object(&uri), JValue::Object(&mode)],
        )?.l()?;
        if descriptor.is_null() {
            let _ = env.call_method(
                &resolver,
                jni::jni_str!("delete"), jni::jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
                &[
                    JValue::Object(&uri),
                    JValue::Object(&JObject::null()),
                    JValue::Object(&JObject::null()),
                ],
            );
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }
        let raw_fd = env.call_method(&descriptor, jni::jni_str!("detachFd"), jni::jni_sig!("()I"), &[])?.i()?;
        if raw_fd < 0 {
            let _ = env.call_method(
                &resolver,
                jni::jni_str!("delete"), jni::jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
                &[
                    JValue::Object(&uri),
                    JValue::Object(&JObject::null()),
                    JValue::Object(&JObject::null()),
                ],
            );
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }
        Ok((uri_text, raw_fd))
    }).map_err(|error| error.to_string())
}

fn insert_pending_image(app: &AndroidApp, display_name: &str, mime_type: &str) -> Result<(String, i32), String> {
    insert_pending_media(app, "content://media/external/images/media", "Pictures/MetaClean/CLEANED", display_name, mime_type)
}

fn insert_pending_video(app: &AndroidApp, display_name: &str, mime_type: &str) -> Result<(String, i32), String> {
    insert_pending_media(app, "content://media/external/video/media", "Movies/MetaClean/CLEANED", display_name, mime_type)
}

fn set_image_pending(app: &AndroidApp, uri_text: &str, pending: bool) -> Result<(), String> {
    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"), jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uri_string = env.new_string(uri_text)?;
        let uri = env.call_static_method(
            jni::jni_str!("android/net/Uri"), jni::jni_str!("parse"), jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&uri_string)],
        )?.l()?;
        let values = env.new_object(jni::jni_str!("android/content/ContentValues"), jni::jni_sig!("()V"), &[])?;
        values_put_int(env, &values, "is_pending", if pending { 1 } else { 0 })?;
        let updated = env.call_method(
            &resolver,
            jni::jni_str!("update"), jni::jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I"),
            &[
                JValue::Object(&uri),
                JValue::Object(&values),
                JValue::Object(&JObject::null()),
                JValue::Object(&JObject::null()),
            ],
        )?.i()?;
        if updated == 0 {
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }
        Ok(())
    }).map_err(|error| error.to_string())
}

fn delete_media_item(app: &AndroidApp, uri_text: &str) {
    let _ = with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"), jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uri_string = env.new_string(uri_text)?;
        let uri = env.call_static_method(
            jni::jni_str!("android/net/Uri"), jni::jni_str!("parse"), jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&uri_string)],
        )?.l()?;
        env.call_method(
            &resolver,
            jni::jni_str!("delete"), jni::jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
            &[
                JValue::Object(&uri),
                JValue::Object(&JObject::null()),
                JValue::Object(&JObject::null()),
            ],
        )?;
        Ok(())
    });
}

fn exported_name(original_name: &str) -> String {
    let path = Path::new(original_name);
    let stem = path.file_stem().and_then(|value| value.to_str()).unwrap_or("image");
    let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("jpg");
    let safe_stem: String = stem.chars()
        .filter(|character| !character.is_control() && *character != '/' && *character != '\\')
        .take(100)
        .collect();
    format!("{}.metaclean.{}", if safe_stem.is_empty() { "image" } else { &safe_stem }, extension.to_ascii_lowercase())
}

/// Export an identity-profile copy to the user's Android gallery. It is limited
/// to JPEG, PNG and WebP images. Android 10+ MediaStore pending publication keeps
/// partial writes hidden; the copy is hashed and inspected before it is published.
pub fn export_identity_copy(
    app: &AndroidApp,
    content_uri: &str,
    original_name: &str,
    profile: &IdentityProfile,
    remove_content_credentials: bool,
) -> Result<String, String> {
    if !content_uri.starts_with("content://media/external/images/media/") {
        return Err("Camera identity editing currently supports still images only. Video originals were left untouched.".into());
    }
    let extension = Path::new(original_name).extension().and_then(|value| value.to_str())
        .unwrap_or("").to_ascii_lowercase();
    let mime_type = match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => return Err("Identity profiles currently support JPEG, PNG and WebP images.".into()),
    };

    let mut source = open_media_file(app, content_uri)?;
    let size = source.metadata().map_err(|error| error.to_string())?.len();
    let limit = crate::processing::max_rewrite_bytes();
    if size == 0 || size > limit || size > isize::MAX as u64 {
        return Err(format!("Image is empty or exceeds the current per-file rewrite limit ({} bytes).", limit));
    }
    let digest = crate::hash::sha256_seekable(&mut source).map_err(|error| error.to_string())?;
    let source_hash = crate::hash::hex_digest(&digest.sha256);
    // SAFETY: read-only mapping; the source descriptor remains alive for this scope.
    let mapped = unsafe { MmapOptions::new().map(&source).map_err(|error| error.to_string())? };
    let output = crate::identity::rewrite_image(&mapped, profile, remove_content_credentials, &source_hash)
        .map_err(|error| format!("Identity profile failed verification: {error}"))?;
    drop(mapped);

    let output_digest = crate::hash::sha256_reader(std::io::Cursor::new(&output))
        .map_err(|error| error.to_string())?;
    if output_digest.sha256 == digest.sha256 && output_digest.bytes_read == digest.bytes_read {
        return Ok(content_uri.to_string());
    }

    let name = exported_name(original_name);
    let (destination_uri, raw_fd) = insert_pending_image(app, &name, mime_type)?;
    let write_result = (|| -> Result<(), String> {
        // SAFETY: openFileDescriptor(..., "w") returns a detached descriptor whose
        // ownership is transferred exactly once to this File.
        let mut destination = unsafe { File::from_raw_fd(raw_fd) };
        destination.write_all(&output).map_err(|error| error.to_string())?;
        destination.sync_all().map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = write_result {
        delete_media_item(app, &destination_uri);
        return Err(format!("Could not write the gallery copy: {error}. The original was not changed."));
    }

    let verification = (|| -> Result<(), String> {
        let mut read_back = open_media_file(app, &destination_uri)?;
        let read_hash = crate::hash::sha256_seekable(&mut read_back)
            .map_err(|error| error.to_string())?;
        let expected = crate::hash::sha256_reader(std::io::Cursor::new(&output))
            .map_err(|error| error.to_string())?;
        if read_hash.sha256 != expected.sha256 || read_hash.bytes_read != expected.bytes_read {
            return Err("Gallery copy did not match the staged output hash.".into());
        }
        crate::metadata::inspect_file(&read_back)
            .map_err(|error| format!("Could not re-inspect gallery copy: {error}"))?;
        Ok(())
    })();
    if let Err(error) = verification {
        delete_media_item(app, &destination_uri);
        return Err(format!("Gallery copy verification failed: {error}. The original was not changed."));
    }

    if let Err(error) = set_image_pending(app, &destination_uri, false) {
        delete_media_item(app, &destination_uri);
        return Err(format!("Could not publish the verified gallery copy: {error}. The original was not changed."));
    }
    Ok(destination_uri)
}

fn is_quicktime_file(source: &mut File) -> Result<bool, String> {
    let mut bytes = [0u8; 4096];
    source.seek(SeekFrom::Start(0)).map_err(|error| error.to_string())?;
    let count = source.read(&mut bytes).map_err(|error| error.to_string())?;
    source.seek(SeekFrom::Start(0)).map_err(|error| error.to_string())?;
    if count < 16 || &bytes[4..8] != b"ftyp" { return Ok(false); }
    let box_size = u32::from_be_bytes(bytes[..4].try_into().map_err(|_| "invalid ftyp size")?) as usize;
    let end = count.min(box_size.max(16));
    if &bytes[8..12] == b"qt  " { return Ok(true); }
    Ok(bytes[16..end].chunks_exact(4).any(|brand| brand == b"qt  "))
}

/// Create a verified, non-destructive cleaned copy for a scanned MediaStore
/// image/video. The original URI is opened read-only and is never updated or deleted.
pub fn export_clean_copy(
    app: &AndroidApp,
    content_uri: &str,
    original_name: &str,
    remove_content_credentials: bool,
) -> Result<(String, usize, u64), String> {
    let is_image = content_uri.starts_with("content://media/external/images/media/");
    let is_video = content_uri.starts_with("content://media/external/video/media/");
    let is_audio = content_uri.starts_with("content://media/external/audio/media/");
    if !is_image && !is_video && !is_audio {
        return Err("Only scanned gallery images, videos and audio can be exported by this cleaner.".into());
    }
    let extension = Path::new(original_name).extension().and_then(|value| value.to_str())
        .unwrap_or("").to_ascii_lowercase();
    let mut source = open_media_file(app, content_uri)?;
    let source_size = source.metadata().map_err(|error| error.to_string())?.len();
    let detected_video = if is_video {
        let mut header = vec![0u8; usize::try_from(source_size.min(4096)).unwrap_or(4096)];
        source.seek(SeekFrom::Start(0)).map_err(|error| error.to_string())?;
        source.read_exact(&mut header).map_err(|error| error.to_string())?;
        source.seek(SeekFrom::Start(0)).map_err(|error| error.to_string())?;
        Some(crate::video::sniff_container(&header).ok_or_else(|| "Not cleaned — unsupported container".to_string())?)
    } else { None };
    let (mime_type, relative_path) = if let Some(container) = detected_video {
        let mime = match container {
            crate::video::VideoContainer::IsoBmff => {
                if is_quicktime_file(&mut source)? { "video/quicktime" } else { "video/mp4" }
            }
            crate::video::VideoContainer::Matroska => "video/x-matroska",
            crate::video::VideoContainer::WebM => "video/webm",
            crate::video::VideoContainer::Avi => "video/x-msvideo",
        };
        (mime, "Movies/MetaClean/CLEANED")
    } else {
        match (is_image, extension.as_str()) {
            (true, "jpg" | "jpeg") => ("image/jpeg", "Pictures/MetaClean/CLEANED"),
            (true, "png") => ("image/png", "Pictures/MetaClean/CLEANED"),
            (true, "webp") => ("image/webp", "Pictures/MetaClean/CLEANED"),
            (true, "gif") => ("image/gif", "Pictures/MetaClean/CLEANED"),
            (false, "m4a" | "m4b") if is_audio => ("audio/mp4", "Music/MetaClean/CLEANED"),
            (false, "mp3") if is_audio => ("audio/mpeg", "Music/MetaClean/CLEANED"),
            (false, "flac") if is_audio => ("audio/flac", "Music/MetaClean/CLEANED"),
            (false, "wav") if is_audio => ("audio/wav", "Music/MetaClean/CLEANED"),
            _ => return Err("Not cleaned — unsupported container".into()),
        }
    };
    let limit = crate::processing::max_rewrite_bytes();
    if source_size == 0 || source_size > limit || source_size > isize::MAX as u64 {
        return Err(if is_video {
            "Not cleaned — unsupported container (file exceeds the safe Android rewrite limit)".into()
        } else {
            format!("Media is empty or exceeds the per-file rewrite limit ({} bytes).", limit)
        });
    }
    let before = crate::hash::sha256_seekable(&mut source)
        .map_err(|error| error.to_string())?;
    // SAFETY: read-only mapping; source remains open for the lifetime of this mapping.
    let mapped = unsafe { MmapOptions::new().map(&source).map_err(|error| error.to_string())? };
    let options = crate::clean::CleanOptions {
        remove_content_credentials,
        mode: crate::clean::ReplaceMode::SeparateCopy,
        delete_original_after_copy: false,
    };
    let (output, removed) = match crate::clean::stage_bytes(&mapped, &options) {
        Ok((bytes, result)) => (bytes, result.removed_segments),
        Err(crate::clean::CleanError::Container(crate::containers::ContainerError::NothingToClean)) => (mapped.to_vec(), 0),
        Err(crate::clean::CleanError::Container(crate::containers::ContainerError::Unsupported)) => {
            return Err("Not cleaned — unsupported container".into());
        }
        Err(error) => return Err(format!("No safe cleaned copy was produced: {error}")),
    };
    drop(mapped);
    let after = crate::hash::sha256_seekable(&mut source)
        .map_err(|error| error.to_string())?;
    if before.sha256 != after.sha256 || before.bytes_read != after.bytes_read {
        return Err("The source changed during inspection. No output was published.".into());
    }
    match crate::containers::clean_metadata(&output, remove_content_credentials) {
        Err(crate::containers::ContainerError::NothingToClean) => {}
        Ok(_) => return Err("Residual removable metadata remains after the clean pass. No output was published.".into()),
        Err(crate::containers::ContainerError::Unsupported) => return Err("Not cleaned — unsupported container".into()),
        Err(error) => return Err(format!("The staged output did not pass the container verifier: {error}")),
    }
    let expected = crate::hash::sha256_reader(std::io::Cursor::new(&output))
        .map_err(|error| error.to_string())?;
    // Even a file with no removable metadata is staged into the dedicated
    // CLEANED folder. The read-back digest is identical by design; the batch
    // replacement flow can then ask Android to remove the old gallery entry
    // only after this separate copy has been published and verified.
    // The cleaned file keeps the user's original filename, but lives in a
    // dedicated CLEANED folder so it is easy to identify and safely replace.
    let destination_name = original_name.to_string();
    let collection = if is_image {
        "content://media/external/images/media"
    } else if is_video {
        "content://media/external/video/media"
    } else {
        "content://media/external/audio/media"
    };
    let (destination_uri, raw_fd) =
        insert_pending_media(app, collection, relative_path, &destination_name, mime_type)?;
    let write_result = (|| -> Result<(), String> {
        // SAFETY: MediaStore transferred ownership of this pending item's writable descriptor.
        let mut destination = unsafe { File::from_raw_fd(raw_fd) };
        destination.write_all(&output).map_err(|error| error.to_string())?;
        destination.sync_all().map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = write_result {
        delete_media_item(app, &destination_uri);
        return Err(format!("Could not write the verified copy: {error}. The original was not changed."));
    }

    let verification = (|| -> Result<(), String> {
        let mut read_back = open_media_file(app, &destination_uri)?;
        let digest = crate::hash::sha256_seekable(&mut read_back)
            .map_err(|error| error.to_string())?;
        if digest.sha256 != expected.sha256 || digest.bytes_read != expected.bytes_read {
            return Err("The gallery copy did not match its staged SHA-256 digest.".into());
        }
        crate::metadata::inspect_file(&read_back)
            .map_err(|error| format!("Could not re-inspect the saved copy: {error}"))?;
        Ok(())
    })();
    if let Err(error) = verification {
        delete_media_item(app, &destination_uri);
        return Err(format!("The output failed verification: {error}. The original was not changed."));
    }
    if let Err(error) = set_image_pending(app, &destination_uri, false) {
        delete_media_item(app, &destination_uri);
        return Err(format!("Could not publish the verified gallery copy: {error}. The original was not changed."));
    }
    Ok((destination_uri, removed, output.len() as u64))
}

/// Whether this Android release exposes the scoped MediaStore delete-consent API.
pub fn supports_delete_requests(app: &AndroidApp) -> bool {
    with_activity(app, |env, _activity| sdk_version(env).map(|sdk| sdk >= 30))
        .unwrap_or(false)
}

/// Ask Android to display its system confirmation UI for deleting one selected
/// gallery item. MetaClean never directly removes the original MediaStore row.
pub fn request_delete_media(app: &AndroidApp, content_uri: &str) -> Result<(), String> {
    request_delete_media_batch(app, &[content_uri.to_string()])
}

/// Ask Android to display one system confirmation for a verified batch of
/// replacement originals. Android owns the final deletion decision.
pub fn request_delete_media_batch(app: &AndroidApp, content_uris: &[String]) -> Result<(), String> {
    if content_uris.is_empty() {
        return Err("There are no original media items awaiting replacement approval.".into());
    }
    if content_uris.len() > 2_000 {
        return Err(format!(
            "Android allows at most 2,000 items in one Delete approval. {} originals remain unchanged; clean a smaller selection.",
            content_uris.len()
        ));
    }
    for content_uri in content_uris {
        let allowed = content_uri.starts_with("content://media/external/images/media/")
            || content_uri.starts_with("content://media/external/video/media/")
            || content_uri.starts_with("content://media/external/audio/media/");
        if !allowed {
            return Err("Only currently indexed MediaStore originals can be selected for deletion.".into());
        }
    }
    let sdk = with_activity(app, |env, _activity| sdk_version(env))
        .map_err(|error| error.to_string())?;
    if sdk < 30 {
        return Err("Android 10 and older does not support this scoped Delete confirmation. The originals were kept.".into());
    }

    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"),
            jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uris = env.new_object(
            jni::jni_str!("java/util/ArrayList"),
            jni::jni_sig!("()V"),
            &[],
        )?;
        for content_uri in content_uris {
            let uri_string = env.new_string(content_uri)?;
            let uri = env.call_static_method(
                jni::jni_str!("android/net/Uri"),
                jni::jni_str!("parse"),
                jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&uri_string)],
            )?.l()?;
            env.call_method(
                &uris,
                jni::jni_str!("add"),
                jni::jni_sig!("(Ljava/lang/Object;)Z"),
                &[JValue::Object(&uri)],
            )?;
        }
        let pending = env.call_static_method(
            jni::jni_str!("android/provider/MediaStore"),
            jni::jni_str!("createDeleteRequest"),
            jni::jni_sig!("(Landroid/content/ContentResolver;Ljava/util/Collection;)Landroid/app/PendingIntent;"),
            &[JValue::Object(&resolver), JValue::Object(&uris)],
        )?.l()?;
        let sender = env.call_method(
            &pending,
            jni::jni_str!("getIntentSender"),
            jni::jni_sig!("()Landroid/content/IntentSender;"),
            &[],
        )?.l()?;
        let fill_in_intent = JObject::null();
        env.call_method(
            activity,
            jni::jni_str!("startIntentSenderForResult"),
            jni::jni_sig!("(Landroid/content/IntentSender;ILandroid/content/Intent;III)V"),
            &[
                JValue::Object(&sender),
                JValue::Int(REQUEST_DELETE_MEDIA_CODE),
                JValue::Object(&fill_in_intent),
                JValue::Int(0),
                JValue::Int(0),
                JValue::Int(0),
            ],
        )?;
        Ok(())
    }).map_err(|error| format!("Android could not open its Delete confirmation: {error}"))
}

/// Whether this Android release exposes the scoped MediaStore trash-consent API.
pub fn supports_trash_requests(app: &AndroidApp) -> bool {
    with_activity(app, |env, _activity| sdk_version(env).map(|sdk| sdk >= 30))
        .unwrap_or(false)
}

/// Ask Android to move a batch of exact duplicates to system Trash. This only
/// opens Android's confirmation UI; MetaClean never directly deletes MediaStore rows.
pub fn request_trash_media(app: &AndroidApp, content_uris: &[String]) -> Result<(), String> {
    if content_uris.is_empty() {
        return Err("Choose at least one duplicate copy to move to Trash.".into());
    }
    if content_uris.len() > 2_000 {
        return Err(format!(
            "Android allows at most 2,000 items in one Trash approval. This scan found {} extra copies. Choose smaller groups and repeat after each approval; no files were changed by this request.",
            content_uris.len()
        ));
    }
    for content_uri in content_uris {
        let allowed = content_uri.starts_with("content://media/external/images/media/")
            || content_uri.starts_with("content://media/external/video/media/")
            || content_uri.starts_with("content://media/external/audio/media/");
        if !allowed {
            return Err("Only currently indexed MediaStore items can be moved to Trash.".into());
        }
    }
    let sdk = with_activity(app, |env, _activity| sdk_version(env))
        .map_err(|error| error.to_string())?;
    if sdk < 30 {
        return Err("Android 10 and older does not support the scoped Trash confirmation. No files were changed.".into());
    }

    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"),
            jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uris = env.new_object(
            jni::jni_str!("java/util/ArrayList"),
            jni::jni_sig!("()V"),
            &[],
        )?;
        for content_uri in content_uris {
            let uri_string = env.new_string(content_uri)?;
            let uri = env.call_static_method(
                jni::jni_str!("android/net/Uri"),
                jni::jni_str!("parse"),
                jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&uri_string)],
            )?.l()?;
            env.call_method(
                &uris,
                jni::jni_str!("add"),
                jni::jni_sig!("(Ljava/lang/Object;)Z"),
                &[JValue::Object(&uri)],
            )?;
        }
        let pending = env.call_static_method(
            jni::jni_str!("android/provider/MediaStore"),
            jni::jni_str!("createTrashRequest"),
            jni::jni_sig!("(Landroid/content/ContentResolver;Ljava/util/Collection;Z)Landroid/app/PendingIntent;"),
            &[JValue::Object(&resolver), JValue::Object(&uris), JValue::Bool(true)],
        )?.l()?;
        let sender = env.call_method(
            &pending,
            jni::jni_str!("getIntentSender"),
            jni::jni_sig!("()Landroid/content/IntentSender;"),
            &[],
        )?.l()?;
        let fill_in_intent = JObject::null();
        env.call_method(
            activity,
            jni::jni_str!("startIntentSenderForResult"),
            jni::jni_sig!("(Landroid/content/IntentSender;ILandroid/content/Intent;III)V"),
            &[
                JValue::Object(&sender),
                JValue::Int(REQUEST_TRASH_MEDIA_CODE),
                JValue::Object(&fill_in_intent),
                JValue::Int(0),
                JValue::Int(0),
                JValue::Int(0),
            ],
        )?;
        Ok(())
    }).map_err(|error| format!("Android could not open its Trash confirmation: {error}"))
}

/// Query scoped MediaStore image/video collections. The scanner never crawls the
/// raw filesystem and never requests MANAGE_EXTERNAL_STORAGE.
pub fn scan_gallery(app: &AndroidApp) -> Result<Vec<MediaItem>, String> {
    let mut items = with_activity(app, |env, activity| {
        let sdk = sdk_version(env)?;
        let access = gallery_access_from_env(env, activity, sdk)?;
        if !access.can_read_any() {
            return Err(jni::errors::Error::NullPtr("Android JNI returned a null reference"));
        }

        let resolver = env.call_method(
            activity,
            jni::jni_str!("getContentResolver"), jni::jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;

        let mut items = Vec::new();

        if access.images || access.selected_media {
            items.extend(query_collection(
                env,
                &resolver,
                "content://media/external/images/media",
                MediaKind::Photo,
                sdk,
            )?);
        }

        if (access.videos || access.selected_media) && items.len() < MAX_GALLERY_ITEMS {
            let remaining = MAX_GALLERY_ITEMS - items.len();
            items.extend(query_collection(
                env,
                &resolver,
                "content://media/external/video/media",
                MediaKind::Video,
                sdk,
            )?.into_iter().take(remaining));
        }


        if access.audio && items.len() < MAX_GALLERY_ITEMS {
            let remaining = MAX_GALLERY_ITEMS - items.len();
            items.extend(query_collection(
                env,
                &resolver,
                "content://media/external/audio/media",
                MediaKind::Audio,
                sdk,
            )?.into_iter().take(remaining));
        }
        Ok(items)
    }).map_err(|e| e.to_string())?;

    // A suffix is not proof that a media container can be rewritten. Sniff
    // real file signatures before marking videos as ready, so the gallery does
    // not invite a Clean action that will only fail later.
    const MAX_CONTAINER_SNIFFS: usize = 2_000;
    let mut checked_videos = 0usize;
    for item in items.iter_mut().filter(|item| item.kind == MediaKind::Video
        && item.state != MediaState::CleanedByMetaClean)
    {
        if checked_videos >= MAX_CONTAINER_SNIFFS {
            item.state = MediaState::NeedsReview;
            continue;
        }
        checked_videos += 1;
        let supported = (|| -> Result<bool, String> {
            if item.size_bytes == 0 || item.size_bytes > crate::processing::max_rewrite_bytes() {
                return Ok(false);
            }
            let mut source = open_media_file(app, &item.content_uri)?;
            let mut header = [0u8; 4096];
            let read = source.read(&mut header).map_err(|error| error.to_string())?;
            Ok(crate::video::sniff_container(&header[..read]).is_some())
        })();
        match supported {
            Ok(true) => {}
            Ok(false) => item.state = MediaState::Unsupported,
            Err(error) => {
                eprintln!("MetaClean could not inspect video {}: {}", item.display_name, error);
                item.state = MediaState::PermissionLost;
            }
        }
    }

    Ok(items)
}

fn query_collection<'local>(
    env: &mut Env<'local>,
    resolver: &JObject<'_>,
    uri_text: &str,
    kind: MediaKind,
    sdk: i32,
) -> jni::errors::Result<Vec<MediaItem>> {
    let mut columns = vec!["_id", "_display_name", "mime_type", "_size", "date_modified"];
    if sdk >= 29 {
        columns.push("relative_path");
    }
    if sdk >= 30 {
        columns.push("generation_added");
        columns.push("generation_modified");
    }

    let uri_string = env.new_string(uri_text)?;
    let uri = env.call_static_method(
        jni::jni_str!("android/net/Uri"), jni::jni_str!("parse"), jni::jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
        &[JValue::Object(&uri_string)],
    )?.l()?;

    let projection = env.new_object_array(
        columns.len() as i32,
        jni::jni_str!("java/lang/String"),
        JObject::null(),
    )?;
    for (index, column) in columns.iter().enumerate() {
        let value = env.new_string(column)?;
        env.set_object_array_element(&projection, index, &value)?;
    }

    let selection = JObject::null();
    let selection_args = JObject::null();
    let sort_order = env.new_string("date_modified DESC")?;
    let cursor = env.call_method(
        resolver,
        jni::jni_str!("query"), jni::jni_sig!("(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;"),
        &[
            JValue::Object(&uri),
            JValue::Object(&projection),
            JValue::Object(&selection),
            JValue::Object(&selection_args),
            JValue::Object(&sort_order),
        ],
    )?.l()?;

    if cursor.is_null() {
        return Ok(Vec::new());
    }

    let mut rows = Vec::new();
    loop {
        let has_next = env.call_method(&cursor, jni::jni_str!("moveToNext"), jni::jni_sig!("()Z"), &[])?.z()?;
        if !has_next || rows.len() >= MAX_GALLERY_ITEMS {
            break;
        }

        let row = env.with_local_frame(24, |row_env| {
            let id = cursor_long(row_env, &cursor, 0)?;
            let name = cursor_string(row_env, &cursor, 1)?
                .unwrap_or_else(|| format!("Media {id}"));
            let mime = cursor_string(row_env, &cursor, 2)?;
            let size = cursor_long(row_env, &cursor, 3)?.max(0) as u64;
            let modified = cursor_long(row_env, &cursor, 4)?;
            let relative_path = if sdk >= 29 {
                cursor_string(row_env, &cursor, 5)?
            } else {
                None
            };
            let generation_added = if sdk >= 30 {
                Some(cursor_long(row_env, &cursor, 6)?)
            } else {
                None
            };
            let generation_modified = if sdk >= 30 {
                Some(cursor_long(row_env, &cursor, 7)?)
            } else {
                None
            };

            let extension = Path::new(&name)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase());

            let resolved_kind = match (kind, mime.as_deref()) {
                (MediaKind::Photo, Some("image/gif" | "image/apng")) => MediaKind::AnimatedImage,
                (MediaKind::Photo, _) if extension.as_deref().is_some_and(is_raw_photo) => MediaKind::RawPhoto,
                _ => kind,
            };
            let table = match kind {
                MediaKind::Video => "video",
                MediaKind::Audio => "audio",
                _ => "images",
            };
            let cleaned_folder = relative_path.as_deref().is_some_and(|path| {
                let normalized = path.replace('\\', "/").to_ascii_lowercase();
                normalized.split('/').collect::<Vec<_>>()
                    .windows(2)
                    .any(|parts| parts[0] == "metaclean" && parts[1] == "cleaned")
            });
            let media_state = if cleaned_folder || name.to_ascii_lowercase().starts_with("cleaned-") {
                MediaState::CleanedByMetaClean
            } else {
                MediaState::New
            };
            Ok::<MediaItem, jni::errors::Error>(MediaItem {
                media_store_id: id.to_string(),
                content_uri: format!("content://media/external/{table}/media/{id}"),
                display_name: name,
                mime_type: mime,
                extension,
                relative_path,
                size_bytes: size,
                modified_epoch_seconds: modified,
                generation_added,
                generation_modified,
                kind: resolved_kind,
                state: media_state,
            })
        })?;

        rows.push(row);
    }

    env.call_method(&cursor, jni::jni_str!("close"), jni::jni_sig!("()V"), &[])?;
    Ok(rows)
}

fn cursor_long(env: &mut Env<'_>, cursor: &JObject<'_>, index: i32) -> jni::errors::Result<i64> {
    Ok(env.call_method(cursor, jni::jni_str!("getLong"), jni::jni_sig!("(I)J"), &[JValue::Int(index)])?.j()?)
}

fn cursor_string(
    env: &mut Env<'_>,
    cursor: &JObject<'_>,
    index: i32,
) -> jni::errors::Result<Option<String>> {
    if index < 0 {
        return Ok(None);
    }
    let value = env.call_method(
        cursor,
        jni::jni_str!("getString"), jni::jni_sig!("(I)Ljava/lang/String;"),
        &[JValue::Int(index)],
    )?.l()?;

    if value.is_null() {
        return Ok(None);
    }
    let value = env.as_cast::<JString>(&value)?;
    Ok(Some(value.to_string()))
}

fn gallery_access_from_env(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    sdk: i32,
) -> jni::errors::Result<GalleryAccess> {
    if sdk <= 32 {
        let legacy = has_permission(env, activity, "android.permission.READ_EXTERNAL_STORAGE")?;
        return Ok(GalleryAccess { images: legacy, videos: legacy, audio: legacy, selected_media: false });
    }

    let images = has_permission(env, activity, "android.permission.READ_MEDIA_IMAGES")?;
    let videos = has_permission(env, activity, "android.permission.READ_MEDIA_VIDEO")?;
    let audio = has_permission(env, activity, "android.permission.READ_MEDIA_AUDIO")?;
    let selected_media = sdk >= 34
        && has_permission(env, activity, "android.permission.READ_MEDIA_VISUAL_USER_SELECTED")?;
    Ok(GalleryAccess { images, videos, audio, selected_media })
}

fn has_permission(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    permission_name: &str,
) -> jni::errors::Result<bool> {
    let permission = env.new_string(permission_name)?;
    let result = env.call_method(
        activity,
        jni::jni_str!("checkSelfPermission"), jni::jni_sig!("(Ljava/lang/String;)I"),
        &[JValue::Object(&permission)],
    )?.i()?;
    Ok(result == PERMISSION_GRANTED)
}

fn sdk_version(env: &mut Env<'_>) -> jni::errors::Result<i32> {
    Ok(env.get_static_field(jni::jni_str!("android/os/Build$VERSION"), jni::jni_str!("SDK_INT"), jni::jni_sig!("I"))?.i()?)
}

fn with_activity<T>(
    app: &AndroidApp,
    callback: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
) -> jni::errors::Result<T> {
    // android-activity documents both pointers as unowned references that
    // remain valid for the lifetime of the AndroidApp.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let raw_activity: jobject = app.activity_as_ptr() as _;
    vm.attach_current_thread(|env| {
        // SAFETY: This is an unowned global Activity reference. Cast keeps
        // ownership external; dropping it must not delete the JNI reference.
        let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw_activity)? };
        callback(env, activity.as_ref())
    })
}

fn is_raw_photo(extension: &str) -> bool {
    matches!(
        extension,
        "dng" | "cr2" | "cr3" | "nef" | "arw" | "raf" | "rw2" | "orf" | "pef"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_photo_extensions_are_classified_without_reading_file_content() {
        assert!(is_raw_photo("dng"));
        assert!(is_raw_photo("nef"));
        assert!(!is_raw_photo("jpg"));
    }

    #[test]
    fn selected_media_grant_allows_a_limited_gallery_query() {
        let access = GalleryAccess { images: false, videos: false, audio: false, selected_media: true };
        assert!(access.can_read_any());
        assert!(!access.is_full());
    }
}
