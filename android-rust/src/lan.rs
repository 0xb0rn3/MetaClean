//! Optional, token-protected private-LAN transfer host.
//!
//! The server binds only after the user starts it. It accepts private-network
//! clients, writes uploads into an isolated temporary workspace, cleans them
//! with the shared Rust container engine, and streams a ZIP back to the sender.

use std::net::{IpAddr, SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use async_stream::try_stream;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path as RoutePath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;
use uuid::Uuid;
use zip::write::SimpleFileOptions;

const GIB_BYTES: u64 = 1024 * 1024 * 1024;

/// Desktop LAN batches default to 10 GiB and can be raised to 100 GiB.
/// Android keeps a smaller 1 GiB default and a 2 GiB ceiling.
fn configured_max_upload_bytes() -> u64 {
    let (default_gib, max_gib) = if cfg!(target_os = "android") {
        (1u64, 2u64)
    } else {
        (10u64, 100u64)
    };
    let override_gib = std::env::var("METACLEAN_LAN_MAX_UPLOAD_GIB").ok();
    clamp_upload_gib(override_gib.as_deref(), default_gib, max_gib)
        .saturating_mul(GIB_BYTES)
}

fn clamp_upload_gib(value: Option<&str>, default_gib: u64, max_gib: u64) -> u64 {
    value
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(default_gib)
        .clamp(1, max_gib)
}

const MAX_FILES: usize = 25;

const STREAM_BUFFER_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LanError {
    #[error("could not start the LAN host: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not initialise the host runtime: {0}")]
    Runtime(String),
    #[error("no private network address is available; connect to Wi-Fi or Ethernet")]
    NoPrivateAddress,
}

/// Return the visible network address without exposing its bearer token.
pub fn display_address(url: &str) -> String {
    url.strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .and_then(|rest| rest.split('/').next())
        .filter(|address| !address.is_empty())
        .unwrap_or("Private network address")
        .to_string()
}

pub struct HostHandle {
    urls: Vec<String>,
    shutdown: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl HostHandle {
    pub fn urls(&self) -> &[String] {
        &self.urls
    }

    pub fn stop(mut self) {
        self.signal_stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    fn signal_stop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

impl Drop for HostHandle {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

#[derive(Clone)]
struct HostState {
    token: String,
    temp_directory: Option<PathBuf>,
}

struct UploadResult {
    files: usize,
    cleaned: usize,
    unchanged: usize,
}

struct IncomingFile {
    name: String,
    path: PathBuf,
}

fn token_matches(candidate: &str, expected: &str) -> bool {
    let left = candidate.as_bytes();
    let right = expected.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    left.iter().zip(right).fold(0u8, |difference, (a, b)| difference | (*a ^ *b)) == 0
}

fn private_client(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_private()),
    }
}

fn accepted_extension(name: &str) -> Option<String> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "mp4" | "mov")
        .then_some(extension)
}

fn safe_display_name(name: &str, index: usize) -> String {
    let basename = Path::new(name).file_name().and_then(|value| value.to_str()).unwrap_or("");
    let cleaned: String = basename.chars()
        .filter(|character| !character.is_control() && *character != '/' && *character != '\\' && *character != ':')
        .take(120)
        .collect();
    if cleaned.trim().is_empty() {
        format!("upload-{index}")
    } else {
        cleaned
    }
}

fn local_ipv4_addresses() -> Vec<IpAddr> {
    let mut addresses = if_addrs::get_if_addrs().unwrap_or_default().into_iter()
        .filter_map(|interface| {
            let address = interface.ip();
            match address {
                IpAddr::V4(ip) if !ip.is_loopback() && ip.is_private() && !ip.is_link_local() => Some(address),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    addresses.sort_by_key(|address| address.to_string());
    addresses.dedup();
    addresses
}

/// Start an ephemeral port host. Calling this function is the user's explicit
/// opt-in; dropping the returned handle revokes the bearer link and stops it.
pub fn start_host() -> Result<HostHandle, LanError> {
    start_host_with_temp_directory(None)
}

/// Start the same host using a caller-provided private temporary directory.
/// Android passes its app-private cache/data directory here.
pub fn start_host_with_temp_directory(temp_directory: Option<PathBuf>) -> Result<HostHandle, LanError> {
    if let Some(directory) = &temp_directory {
        std::fs::create_dir_all(directory)?;
    }
    let addresses = local_ipv4_addresses();
    if addresses.is_empty() {
        return Err(LanError::NoPrivateAddress);
    }

    let listener = StdTcpListener::bind(("0.0.0.0", 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let token = Uuid::new_v4().simple().to_string();
    let urls = addresses.iter()
        .map(|address| format!("http://{address}:{port}/?token={token}"))
        .collect::<Vec<_>>();

    let state = HostState { token, temp_directory };
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let worker = thread::Builder::new()
        .name("metaclean-lan-host".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("MetaClean LAN runtime failed: {error}");
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(error) => {
                        eprintln!("MetaClean LAN listener failed: {error}");
                        return;
                    }
                };
                let router = Router::new()
                    .route("/", get(portal))
                    .route("/upload/{token}", post(upload))
                    .route("/health", get(health))
                    .layer(DefaultBodyLimit::max(usize::try_from(configured_max_upload_bytes()).unwrap_or(usize::MAX).saturating_add(2 * 1024 * 1024)))
                    .with_state(state);

                let server = axum::serve(
                    listener,
                    router.into_make_service_with_connect_info::<SocketAddr>(),
                ).with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                });
                if let Err(error) = server.await {
                    eprintln!("MetaClean LAN host stopped: {error}");
                }
            });
        })?;

    Ok(HostHandle {
        urls,
        shutdown: Some(shutdown_tx),
        worker: Some(worker),
    })
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "service": "MetaClean", "state": "ready" }))
}

async fn portal(
    State(state): State<HostState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if !private_client(peer.ip()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let token = query.get("token").map(String::as_str).unwrap_or_default();
    if !token_matches(token, &state.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let html = format!(r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="color-scheme" content="dark"><meta name="referrer" content="no-referrer"><meta name="theme-color" content='#050608'>
<title>MetaClean · Private transfer</title>
<style>
:root{{color-scheme:dark;--bg:#050608;--surface:#0C0F12;--raised:#151A1F;--text:#F1F4F5;--muted:#B3BDC3;--dim:#87939A;--line:#303940;--accent:#8BC9A7;--accent-ink:#101B16}}
*{{box-sizing:border-box}}body{{margin:0;min-height:100vh;min-height:100svh;padding:max(24px,env(safe-area-inset-top)) 16px max(24px,env(safe-area-inset-bottom));background:var(--bg);color:var(--text);font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif;display:grid;place-items:center}}
main{{width:min(100%,620px)}}section{{padding:clamp(20px,5vw,34px);border:1px solid var(--line);border-radius:12px;background:var(--surface)}}
.brand{{display:flex;align-items:center;gap:10px;margin-bottom:32px}}.mark{{width:32px;height:32px;display:grid;place-items:center;border-radius:8px;background:#D6E0E4;color:#11171B;font:800 13px ui-monospace,monospace}}
.tag{{margin-left:auto;padding:5px 8px;border:1px solid var(--line);border-radius:6px;color:var(--dim);font:10px ui-monospace,monospace;letter-spacing:.07em}}
.eyebrow{{margin:0 0 12px;color:var(--accent);font:11px ui-monospace,monospace;letter-spacing:.08em;text-transform:uppercase}}
h1{{margin:0;max-width:500px;font-size:clamp(30px,6vw,42px);line-height:1.08;letter-spacing:-.045em;font-weight:650}}
p{{color:var(--muted)}}.intro{{margin:16px 0 28px;font-size:14px}}
label{{display:block;margin:0 0 9px;font-size:13px;font-weight:600}}
input[type=file]{{display:block;width:100%;min-height:96px;padding:18px;border:1px dashed #52615A;border-radius:8px;background:#101519;color:var(--muted)}}
button{{width:100%;min-height:50px;margin-top:22px;border:1px solid var(--accent);border-radius:8px;background:var(--accent);color:var(--accent-ink);font:650 14px system-ui,sans-serif}}
button:disabled{{opacity:.55}}.note{{margin-top:24px;padding:14px 15px;border:1px solid var(--line);border-radius:8px;background:var(--raised);font-size:12px;line-height:1.6}}
@media(max-width:440px){{section{{padding:22px 18px}}.brand{{margin-bottom:26px}}h1{{font-size:clamp(28px,8vw,38px)}}}}
.note strong{{display:block;margin-bottom:4px;color:var(--text)}}small{{display:block;margin-top:12px;color:var(--dim)}}
</style></head><body><main><section>
<div class="brand"><span class="mark">M</span><strong>MetaClean</strong><span class="tag">PRIVATE TRANSFER</span></div>
<p class="eyebrow">Local network · temporary session</p>
<h1>Send files to this device.</h1>
<p class="intro">Choose supported media. This host processes them locally and returns verified cleaned copies in a ZIP archive.</p>
<form id="upload" method="post" action="/upload/{token}" enctype="multipart/form-data">
<label for="files">Select files</label>
<input id="files" name="files" type="file" multiple required accept=".jpg,.jpeg,.png,.webp,.mp4,.mov">
<small>Up to {max_files} files · Maximum {max_gib} GiB per batch</small>
<button id="submit" type="submit">Upload and clean files</button>
</form>
<div class="note"><strong>Temporary, non-destructive processing</strong>Uploads are held in a temporary workspace while processing and transferring. Files on the sending device are never changed. This host does not expose its local media folders.</div>
<small>Use this link only with people you trust on the same private Wi-Fi or local network. Stop hosting in MetaClean to revoke the link.</small>
</section></main>
<script>
document.getElementById('upload').addEventListener('submit',function(event){{const files=document.getElementById('files');if(!files.files.length)return;if(files.files.length>{max_files}){{event.preventDefault();alert('Choose no more than {max_files} files.');return;}}const button=document.getElementById('submit');button.disabled=true;button.textContent='Uploading and cleaning…';}});
</script>
</body></html>"#, token = state.token, max_files = MAX_FILES, max_gib = configured_max_upload_bytes() / GIB_BYTES);
    Html(html).into_response()
}

async fn upload(
    State(state): State<HostState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RoutePath(token): RoutePath<String>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if !private_client(peer.ip()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !token_matches(&token, &state.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // A LAN bearer link is a capability: never let another website trick a
    // browser holding that link into uploading files (DNS rebinding / CSRF).
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok()) {
        let host = headers.get(header::HOST).and_then(|value| value.to_str().ok()).unwrap_or("");
        if origin != format!("http://{host}") {
            return (StatusCode::FORBIDDEN, "Cross-origin uploads are not allowed.").into_response();
        }
    } else {
        let fetch_site = headers.get("sec-fetch-site").and_then(|value| value.to_str().ok()).unwrap_or("");
        if !matches!(fetch_site, "" | "same-origin" | "none") {
            return (StatusCode::FORBIDDEN, "Cross-origin uploads are not allowed.").into_response();
        }
    }

    let workspace = match state.temp_directory.as_ref() {
        Some(directory) => tempfile::Builder::new().prefix("metaclean-lan-").tempdir_in(directory),
        None => tempfile::tempdir(),
    };
    let workspace = match workspace {
        Ok(workspace) => workspace,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let workspace_path = workspace.path().to_path_buf();
    let mut incoming = Vec::new();
    let mut total_bytes = 0u64;

    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        };
        if field.name() != Some("files") {
            continue;
        }
        if incoming.len() >= MAX_FILES {
            return (StatusCode::PAYLOAD_TOO_LARGE, "Too many files in one batch.").into_response();
        }
        let original_name = field.file_name().unwrap_or("upload").to_string();
        let safe_name = safe_display_name(&original_name, incoming.len() + 1);
        let Some(extension) = accepted_extension(&safe_name) else {
            return (StatusCode::UNSUPPORTED_MEDIA_TYPE, format!("Unsupported file type: {safe_name}")).into_response();
        };
        let file_path = workspace_path.join(format!("source-{:02}.{extension}", incoming.len() + 1));
        let mut output = match tokio::fs::File::create(&file_path).await {
            Ok(output) => output,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        let mut field = field;
        loop {
            let chunk = match field.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            };
            total_bytes = total_bytes.saturating_add(chunk.len() as u64);
            if total_bytes > configured_max_upload_bytes() {
                return (StatusCode::PAYLOAD_TOO_LARGE, "Batch exceeds the configured upload limit.").into_response();
            }
            if output.write_all(&chunk).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
        if output.flush().await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        drop(output);
        incoming.push(IncomingFile { name: safe_name, path: file_path });
    }

    if incoming.is_empty() {
        return (StatusCode::BAD_REQUEST, "Choose at least one supported file.").into_response();
    }

    let zip_path = workspace_path.join("MetaClean-cleaned.zip");
    let worker_path = workspace_path.clone();
    let worker_zip_path = zip_path.clone();
    let result = tokio::task::spawn_blocking(move || create_archive(&worker_path, &incoming, &worker_zip_path)).await;
    let summary = match result {
        Ok(Ok(summary)) => summary,
        Ok(Err(message)) => return (StatusCode::UNPROCESSABLE_ENTITY, message).into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    let archive_bytes = match tokio::fs::metadata(&zip_path).await {
        Ok(metadata) => metadata.len(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let stream: std::pin::Pin<
        Box<dyn futures_core::Stream<Item = Result<Bytes, std::io::Error>> + Send>,
    > = Box::pin(try_stream! {
        // Keep the temporary workspace alive until the response stream closes.
        let _workspace = workspace;
        let mut file = tokio::fs::File::open(&zip_path).await?;
        let mut buffer = vec![0u8; STREAM_BUFFER_BYTES];
        loop {
            let count = file.read(&mut buffer).await?;
            if count == 0 { break; }
            yield Bytes::copy_from_slice(&buffer[..count]);
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, "attachment; filename=\"MetaClean-cleaned.zip\"")
        .header("x-metaclean-result", format!(
            "files={};cleaned={};unchanged={};bytes={}",
            summary.files, summary.cleaned, summary.unchanged, archive_bytes
        ))
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn create_archive(
    workspace: &Path,
    incoming: &[IncomingFile],
    archive_path: &Path,
) -> Result<UploadResult, String> {
    let archive_file = std::fs::File::create(archive_path).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipWriter::new(archive_file);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored).large_file(true)
        .unix_permissions(0o600);
    let mut cleaned = 0usize;
    let mut unchanged = 0usize;

    for (index, incoming_file) in incoming.iter().enumerate() {
        let output_name = format!("{:02}_{}", index + 1, incoming_file.name);
        let output_path = workspace.join(format!("cleaned-{:02}", index + 1));
        let summary = crate::processing::clean_to_copy(&incoming_file.path, &output_path, false)
            .map_err(|error| format!("{}: {error}", incoming_file.name))?;
        if summary.changed { cleaned += 1; } else { unchanged += 1; }

        archive.start_file(output_name, options).map_err(|error| error.to_string())?;
        let mut file = std::fs::File::open(&output_path).map_err(|error| error.to_string())?;
        std::io::copy(&mut file, &mut archive).map_err(|error| error.to_string())?;
    }

    let archive_file = archive.finish().map_err(|error| error.to_string())?;
    archive_file.sync_all().map_err(|error| error.to_string())?;
    Ok(UploadResult {
        files: incoming.len(),
        cleaned,
        unchanged,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_address_omits_private_bearer_token() {
        assert_eq!(
            display_address("http://192.168.1.20:44079/?token=abc123"),
            "192.168.1.20:44079"
        );
        assert_eq!(display_address("invalid-link"), "Private network address");
    }

    #[test]
    fn upload_names_are_reduced_to_safe_basenames() {
        assert_eq!(safe_display_name("../../private.jpg", 1), "private.jpg");
        assert_eq!(safe_display_name("", 2), "upload-2");
    }

    #[test]
    fn only_registered_container_types_are_accepted() {
        assert_eq!(accepted_extension("image.JPG"), Some("jpg".into()));
        assert_eq!(accepted_extension("clip.mov"), Some("mov".into()));
        assert_eq!(accepted_extension("document.pdf"), None);
    }

    #[test]
    fn bearer_token_comparison_rejects_wrong_lengths_and_values() {
        assert!(token_matches("aabb", "aabb"));
        assert!(!token_matches("aabb", "aabc"));
        assert!(!token_matches("aab", "aabb"));
    }

    #[test]
    fn public_clients_are_not_accepted() {
        assert!(!private_client("8.8.8.8".parse().unwrap()));
        assert!(private_client("192.168.1.10".parse().unwrap()));
    }
}


#[cfg(test)]
mod lan_upload_limit_tests {
    use super::clamp_upload_gib;

    #[test]
    fn desktop_upload_limit_is_bounded_and_has_safe_fallbacks() {
        assert_eq!(clamp_upload_gib(Some("64"), 10, 100), 64);
        assert_eq!(clamp_upload_gib(Some("999"), 10, 100), 100);
        assert_eq!(clamp_upload_gib(Some("0"), 10, 100), 1);
        assert_eq!(clamp_upload_gib(Some("not-a-number"), 10, 100), 10);
        assert_eq!(clamp_upload_gib(None, 10, 100), 10);
    }

    #[test]
    fn android_upload_limit_can_never_exceed_two_gib() {
        assert_eq!(clamp_upload_gib(Some("20"), 1, 2), 2);
        assert_eq!(clamp_upload_gib(None, 1, 2), 1);
    }
}
