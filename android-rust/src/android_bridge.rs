use std::fs::File;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::path::Path;

use memmap2::MmapOptions;

use jni::{
    Env, jni_sig, jni_str,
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
const MAX_GALLERY_ITEMS: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalleryAccess {
    pub images: bool,
    pub videos: bool,
    pub selected_media: bool,
}

impl GalleryAccess {
    pub fn can_read_any(&self) -> bool {
        self.images || self.videos || self.selected_media
    }

    pub fn is_full(&self) -> bool {
        self.images && self.videos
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
                    "android.permission.READ_MEDIA_VISUAL_USER_SELECTED",
                ]
            } else if sdk >= 33 {
                &[
                    "android.permission.READ_MEDIA_IMAGES",
                    "android.permission.READ_MEDIA_VIDEO",
                ]
            } else {
                &["android.permission.READ_EXTERNAL_STORAGE"]
            };

            let string_class = env.find_class(jni_str!("java/lang/String"))?;
            let array = env.new_object_array(
                permissions.len(),
                &string_class,
                JObject::null(),
            )?;

            for (index, permission) in permissions.iter().enumerate() {
                let value = env.new_string(permission)?;
                env.set_object_array_element(&array, index, &value)?;
            }

            env.call_method(
                activity,
                jni_str!("requestPermissions"),
            jni_sig!("([Ljava/lang/String;I)V"),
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
    if !is_image && !is_video {
        return Err("Only scanned MediaStore image/video items can be opened.".to_string());
    }

    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uri_string = env.new_string(content_uri)?;
        let uri = env.call_static_method(
            jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&uri_string)],
        )?.l()?;
        let mode = env.new_string("r")?;
        let descriptor = env.call_method(
            &resolver,
            jni_str!("openFileDescriptor"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"),
            &[JValue::Object(&uri), JValue::Object(&mode)],
        )?.l()?;

        if descriptor.is_null() {
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }

        let raw_fd = env.call_method(&descriptor, jni_str!("detachFd"),
            jni_sig!("()I"), &[])?.i()?;
        if raw_fd < 0 {
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }

        // SAFETY: ParcelFileDescriptor.detachFd() transfers ownership of this
        // descriptor to native code. File closes it exactly once on drop.
        Ok(unsafe { File::from_raw_fd(raw_fd) })
    }).map_err(|error| error.to_string())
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
        jni_str!("put"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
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
        jni_str!("java/lang/Integer"),
            jni_str!("valueOf"),
            jni_sig!("(I)Ljava/lang/Integer;"),
        &[JValue::Int(value)],
    )?.l()?;
    env.call_method(
        values,
        jni_str!("put"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/Integer;)V"),
        &[JValue::Object(&key), JValue::Object(&value)],
    )?;
    Ok(())
}

/// Insert a new, private pending MediaStore image item and transfer its writable
/// descriptor to Rust. Android 10+ owns publication via IS_PENDING; the original
/// gallery item is never opened for writing.
fn insert_pending_image(
    app: &AndroidApp,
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
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let collection_string = env.new_string("content://media/external/images/media")?;
        let collection = env.call_static_method(
            jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&collection_string)],
        )?.l()?;
        let values = env.new_object(jni_str!("android/content/ContentValues"), jni_sig!("()V"), &[])?;
        values_put_string(env, &values, "display_name", display_name)?;
        values_put_string(env, &values, "mime_type", mime_type)?;
        values_put_string(env, &values, "relative_path", "Pictures/MetaClean")?;
        values_put_int(env, &values, "is_pending", 1)?;
        let uri = env.call_method(
            &resolver,
            jni_str!("insert"),
            jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;"),
            &[JValue::Object(&collection), JValue::Object(&values)],
        )?.l()?;
        if uri.is_null() {
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }
        let uri_text_object = env.call_method(&uri, jni_str!("toString"),
            jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        let uri_text_string = env.cast_local::<JString>(uri_text_object)?;
        let uri_text = uri_text_string.to_string();
        let mode = env.new_string("w")?;
        let descriptor = env.call_method(
            &resolver,
            jni_str!("openFileDescriptor"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"),
            &[JValue::Object(&uri), JValue::Object(&mode)],
        )?.l()?;
        if descriptor.is_null() {
            let _ = env.call_method(
                &resolver,
                jni_str!("delete"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
                &[
                    JValue::Object(&uri),
                    JValue::Object(&JObject::null()),
                    JValue::Object(&JObject::null()),
                ],
            );
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }
        let raw_fd = env.call_method(&descriptor, jni_str!("detachFd"),
            jni_sig!("()I"), &[])?.i()?;
        if raw_fd < 0 {
            let _ = env.call_method(
                &resolver,
                jni_str!("delete"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
                &[
                    JValue::Object(&uri),
                    JValue::Object(&JObject::null()),
                    JValue::Object(&JObject::null()),
                ],
            );
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }
        Ok((uri_text, raw_fd))
    }).map_err(|error| error.to_string())
}

fn set_image_pending(app: &AndroidApp, uri_text: &str, pending: bool) -> Result<(), String> {
    with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uri_string = env.new_string(uri_text)?;
        let uri = env.call_static_method(
            jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&uri_string)],
        )?.l()?;
        let values = env.new_object(jni_str!("android/content/ContentValues"), jni_sig!("()V"), &[])?;
        values_put_int(env, &values, "is_pending", if pending { 1 } else { 0 })?;
        let updated = env.call_method(
            &resolver,
            jni_str!("update"),
            jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I"),
            &[
                JValue::Object(&uri),
                JValue::Object(&values),
                JValue::Object(&JObject::null()),
                JValue::Object(&JObject::null()),
            ],
        )?.i()?;
        if updated == 0 {
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }
        Ok(())
    }).map_err(|error| error.to_string())
}

fn delete_media_item(app: &AndroidApp, uri_text: &str) {
    let _ = with_activity(app, |env, activity| {
        let resolver = env.call_method(
            activity,
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?.l()?;
        let uri_string = env.new_string(uri_text)?;
        let uri = env.call_static_method(
            jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
            &[JValue::Object(&uri_string)],
        )?.l()?;
        env.call_method(
            &resolver,
            jni_str!("delete"),
            jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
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

    let source = open_media_file(app, content_uri)?;
    let size = source.metadata().map_err(|error| error.to_string())?.len();
    let limit = crate::processing::max_rewrite_bytes();
    if size == 0 || size > limit || size > isize::MAX as u64 {
        return Err(format!("Image is empty or exceeds the current per-file rewrite limit ({} bytes).", limit));
    }
    let digest_file = source.try_clone().map_err(|error| error.to_string())?;
    let digest = crate::hash::sha256_reader(digest_file).map_err(|error| error.to_string())?;
    let source_hash = crate::hash::hex_digest(&digest.sha256);
    // SAFETY: read-only mapping; the source descriptor remains alive for this scope.
    let mapped = unsafe { MmapOptions::new().map(&source).map_err(|error| error.to_string())? };
    let output = crate::identity::rewrite_image(&mapped, profile, false, &source_hash)
        .map_err(|error| format!("Identity profile failed verification: {error}"))?;
    drop(mapped);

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
        let read_back = open_media_file(app, &destination_uri)?;
        let read_hash = crate::hash::sha256_reader(read_back.try_clone().map_err(|error| error.to_string())?)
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

/// Query scoped MediaStore image/video collections. The scanner never crawls the
/// raw filesystem and never requests MANAGE_EXTERNAL_STORAGE.
pub fn scan_gallery(app: &AndroidApp) -> Result<Vec<MediaItem>, String> {
    with_activity(app, |env, activity| {
        let sdk = sdk_version(env)?;
        let access = gallery_access_from_env(env, activity, sdk)?;
        if !access.can_read_any() {
            return Err(jni::errors::Error::NullPtr("Android framework returned a null object or invalid descriptor"));
        }

        let resolver = env.call_method(
            activity,
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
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

        Ok(items)
    }).map_err(|e| e.to_string())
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
        jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
        &[JValue::Object(&uri_string)],
    )?.l()?;

    let string_class = env.find_class(jni_str!("java/lang/String"))?;
    let projection = env.new_object_array(
        columns.len(),
        &string_class,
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
        jni_str!("query"),
            jni_sig!("(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;"),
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
        let has_next = env.call_method(&cursor, jni_str!("moveToNext"),
            jni_sig!("()Z"), &[])?.z()?;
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
            let table = if kind == MediaKind::Video { "video" } else { "images" };
            Ok(MediaItem {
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
                state: MediaState::New,
            })
        })?;

        rows.push(row);
    }

    env.call_method(&cursor, jni_str!("close"),
            jni_sig!("()V"), &[])?;
    Ok(rows)
}

fn cursor_long(env: &mut Env<'_>, cursor: &JObject<'_>, index: i32) -> jni::errors::Result<i64> {
    Ok(env.call_method(cursor, jni_str!("getLong"),
            jni_sig!("(I)J"), &[JValue::Int(index)])?.j()?)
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
        jni_str!("getString"),
            jni_sig!("(I)Ljava/lang/String;"),
        &[JValue::Int(index)],
    )?.l()?;

    if value.is_null() {
        return Ok(None);
    }
    let value = env.cast_local::<JString>(value)?;
    Ok(Some(value.to_string()))
}

fn gallery_access_from_env(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    sdk: i32,
) -> jni::errors::Result<GalleryAccess> {
    if sdk <= 32 {
        let legacy = has_permission(env, activity, "android.permission.READ_EXTERNAL_STORAGE")?;
        return Ok(GalleryAccess { images: legacy, videos: legacy, selected_media: false });
    }

    let images = has_permission(env, activity, "android.permission.READ_MEDIA_IMAGES")?;
    let videos = has_permission(env, activity, "android.permission.READ_MEDIA_VIDEO")?;
    let selected_media = sdk >= 34
        && has_permission(env, activity, "android.permission.READ_MEDIA_VISUAL_USER_SELECTED")?;
    Ok(GalleryAccess { images, videos, selected_media })
}

fn has_permission(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    permission_name: &str,
) -> jni::errors::Result<bool> {
    let permission = env.new_string(permission_name)?;
    let result = env.call_method(
        activity,
        jni_str!("checkSelfPermission"),
            jni_sig!("(Ljava/lang/String;)I"),
        &[JValue::Object(&permission)],
    )?.i()?;
    Ok(result == PERMISSION_GRANTED)
}

fn sdk_version(env: &mut Env<'_>) -> jni::errors::Result<i32> {
    Ok(env.get_static_field(jni_str!("android/os/Build$VERSION"), jni_str!("SDK_INT"), jni_sig!("I"))?.i()?)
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
        let access = GalleryAccess { images: false, videos: false, selected_media: true };
        assert!(access.can_read_any());
        assert!(!access.is_full());
    }
}
