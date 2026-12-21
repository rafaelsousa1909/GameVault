use crate::{
    db::{archive, Database},
    tracker::Tracker,
};
use reqwest::{header, redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use tempfile::TempDir;

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DRIVE_FILES_URL: &str = "https://www.googleapis.com/drive/v3/files";
const DRIVE_UPLOAD_URL: &str = "https://www.googleapis.com/upload/drive/v3/files";
const DRIVE_ABOUT_URL: &str = "https://www.googleapis.com/drive/v3/about";
const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const BACKUP_FILE_NAME: &str = "GameVault_Cloud_Backup.zip";
const USER_AGENT: &str = "GameVault/0.3 (Windows Desktop Library)";
const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const OAUTH_TIMEOUT: Duration = Duration::from_secs(180);

pub(crate) const CONSOLE_URL: &str = "https://console.cloud.google.com/apis/credentials";

static HTTP_CLIENT: OnceLock<Client> = OnceLock::new();
static SYNC_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static STATE_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default)]
pub(crate) struct StoredGoogleDrive {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub account_email: Option<String>,
    pub file_id: Option<String>,
    pub auto_backup: bool,
    pub last_backup_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct GoogleDriveStatus {
    pub client_id: String,
    pub has_client_secret: bool,
    pub connected: bool,
    pub account_email: Option<String>,
    pub auto_backup: bool,
    pub last_backup_at: Option<String>,
    pub remote_modified_at: Option<String>,
    pub remote_size_bytes: Option<u64>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct AboutResponse {
    user: Option<AboutUser>,
}

#[derive(Deserialize)]
struct AboutUser {
    #[serde(rename = "emailAddress")]
    email_address: Option<String>,
}

#[derive(Deserialize)]
struct FileListResponse {
    #[serde(default)]
    files: Vec<DriveFile>,
}

#[derive(Clone, Debug, Deserialize)]
struct DriveFile {
    id: String,
    #[serde(rename = "modifiedTime")]
    modified_time: Option<String>,
    size: Option<String>,
}

fn client() -> Result<&'static Client, String> {
    if let Some(c) = HTTP_CLIENT.get() {
        return Ok(c);
    }
    let built = Client::builder()
        .tls_backend_native()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .redirect(Policy::none())
        .user_agent(USER_AGENT)
        .build()
        .map_err(|_| "Could not initialize the Google Drive HTTP client.".to_owned())?;
    Ok(HTTP_CLIENT.get_or_init(|| built))
}

fn make_state_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let seq = STATE_COUNTER.fetch_add(1, Ordering::Relaxed) as u128;
    let mixed = nanos ^ (pid.wrapping_shl(64)) ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    format!("gv{mixed:032x}{seq:08x}")
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(val) = u8::from_str_radix(hex, 16) {
                        out.push(val);
                        i += 3;
                        continue;
                    }
                }
                out.push(b'%');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_query_param(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == name {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

fn parse_oauth_callback(request_line: &str, expected_state: &str) -> Result<String, String> {
    let path = request_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| "Invalid OAuth callback request.".to_owned())?;
    let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
    if let Some(err) = extract_query_param(query, "error") {
        return Err(format!("Google sign-in was cancelled ({err})."));
    }
    let state = extract_query_param(query, "state").unwrap_or_default();
    if state != expected_state {
        return Err("OAuth state mismatch. Please try signing in again.".into());
    }
    extract_query_param(query, "code")
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| "Google did not return an authorization code.".to_owned())
}

fn wait_for_oauth_code(listener: TcpListener, expected_state: String) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + OAUTH_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.contains("/favicon.ico") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let result = parse_oauth_callback(first_line, &expected_state);
                let (status, body) = match &result {
                    Ok(_) => (
                        "200 OK",
                        "<!doctype html><html><head><meta charset='utf-8'><title>GameVault</title></head><body style='font-family:Segoe UI,sans-serif;background:#0e1015;color:#eef2ff;display:flex;align-items:center;justify-content:center;height:100vh;margin:0'><div style='text-align:center'><h2>Google Drive ligado ao GameVault!</h2><p>Podes fechar esta aba e voltar à aplicação.</p></div></body></html>",
                    ),
                    Err(msg) => (
                        "400 Bad Request",
                        if msg.contains("cancelled") {
                            "<!doctype html><html><head><meta charset='utf-8'><title>GameVault</title></head><body style='font-family:Segoe UI,sans-serif;background:#0e1015;color:#fca5a5;display:flex;align-items:center;justify-content:center;height:100vh;margin:0'><div style='text-align:center'><h2>Autenticação cancelada</h2><p>Podes fechar esta aba.</p></div></body></html>"
                        } else {
                            "<!doctype html><html><head><meta charset='utf-8'><title>GameVault</title></head><body style='font-family:Segoe UI,sans-serif;background:#0e1015;color:#fca5a5;display:flex;align-items:center;justify-content:center;height:100vh;margin:0'><div style='text-align:center'><h2>Erro na ligação ao Google Drive</h2><p>Podes fechar esta aba e tentar novamente no GameVault.</p></div></body></html>"
                        },
                    ),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
                return result;
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("Timed out waiting for Google sign-in.".into());
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(err) => return Err(format!("OAuth callback listener failed: {err}")),
        }
    }
}

async fn exchange_code(
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
) -> Result<TokenResponse, String> {
    let mut form = format!(
        "client_id={}&code={}&grant_type=authorization_code&redirect_uri={}",
        percent_encode(client_id),
        percent_encode(code),
        percent_encode(redirect_uri),
    );
    if !client_secret.is_empty() {
        form.push_str("&client_secret=");
        form.push_str(&percent_encode(client_secret));
    }
    let response = client()?
        .post(TOKEN_URL)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form)
        .send()
        .await
        .map_err(|_| "Could not reach Google OAuth servers.".to_owned())?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "Could not read Google OAuth response.".to_owned())?;
    if !status.is_success() {
        let detail = String::from_utf8_lossy(&bytes);
        return Err(format!("Google sign-in failed (HTTP {}): {detail}", status.as_u16()));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "Google returned an invalid token response.".to_owned())
}

async fn refresh_access_token(stored: &StoredGoogleDrive) -> Result<String, String> {
    if stored.client_id.trim().is_empty() || stored.refresh_token.trim().is_empty() {
        return Err("Google Drive is not connected.".into());
    }
    let mut form = format!(
        "client_id={}&refresh_token={}&grant_type=refresh_token",
        percent_encode(stored.client_id.trim()),
        percent_encode(stored.refresh_token.trim()),
    );
    if !stored.client_secret.trim().is_empty() {
        form.push_str("&client_secret=");
        form.push_str(&percent_encode(stored.client_secret.trim()));
    }
    let response = client()?
        .post(TOKEN_URL)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form)
        .send()
        .await
        .map_err(|_| "Could not reach Google OAuth servers.".to_owned())?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "Could not read Google OAuth refresh response.".to_owned())?;
    if !status.is_success() {
        return Err(format!(
            "Google Drive authorization expired (HTTP {}). Please reconnect.",
            status.as_u16()
        ));
    }
    let token: TokenResponse = serde_json::from_slice(&bytes)
        .map_err(|_| "Google returned an invalid refresh response.".to_owned())?;
    Ok(token.access_token)
}

async fn fetch_account_email(access_token: &str) -> Option<String> {
    let response = client()
        .ok()?
        .get(DRIVE_ABOUT_URL)
        .query(&[("fields", "user(emailAddress)")])
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    let about: AboutResponse = serde_json::from_slice(&bytes).ok()?;
    about.user.and_then(|u| u.email_address)
}

async fn find_remote_backup(
    access_token: &str,
    preferred_id: Option<&str>,
) -> Result<Option<DriveFile>, String> {
    let http = client()?;
    if let Some(id) = preferred_id.filter(|id| !id.trim().is_empty()) {
        let resp = http
            .get(format!("{DRIVE_FILES_URL}/{id}"))
            .query(&[("fields", "id,modifiedTime,size,trashed")])
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|_| "Could not check Google Drive backup.".to_owned())?;
        if resp.status().is_success() {
            let bytes = resp.bytes().await.map_err(|_| "Could not read Drive metadata.".to_owned())?;
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if val.get("trashed").and_then(|v| v.as_bool()) != Some(true) {
                    if let Ok(file) = serde_json::from_value::<DriveFile>(val) {
                        return Ok(Some(file));
                    }
                }
            }
        }
    }

    let query = format!("name = '{BACKUP_FILE_NAME}' and trashed = false");
    let resp = http
        .get(DRIVE_FILES_URL)
        .query(&[
            ("q", query.as_str()),
            ("spaces", "drive"),
            ("fields", "files(id,modifiedTime,size)"),
            ("orderBy", "modifiedTime desc"),
            ("pageSize", "1"),
        ])
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|_| "Could not search Google Drive.".to_owned())?;
    if !resp.status().is_success() {
        return Err(format!(
            "Google Drive returned HTTP {} while searching backups.",
            resp.status().as_u16()
        ));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|_| "Could not read Google Drive file list.".to_owned())?;
    let list: FileListResponse = serde_json::from_slice(&bytes)
        .map_err(|_| "Google Drive returned an invalid file list.".to_owned())?;
    Ok(list.files.into_iter().next())
}

pub(crate) async fn get_status(
    database: &Database,
    check_remote: bool,
) -> Result<GoogleDriveStatus, String> {
    let stored = database.gdrive_settings()?;
    let connected = !stored.refresh_token.is_empty() && !stored.client_id.is_empty();
    let mut remote_modified_at = None;
    let mut remote_size_bytes = None;

    if check_remote && connected {
        if let Ok(token) = refresh_access_token(&stored).await {
            if let Ok(Some(file)) = find_remote_backup(&token, stored.file_id.as_deref()).await {
                remote_modified_at = file.modified_time;
                remote_size_bytes = file.size.and_then(|s| s.parse::<u64>().ok());
            }
        }
    }

    Ok(GoogleDriveStatus {
        client_id: stored.client_id,
        has_client_secret: !stored.client_secret.is_empty(),
        connected,
        account_email: stored.account_email,
        auto_backup: stored.auto_backup,
        last_backup_at: stored.last_backup_at,
        remote_modified_at,
        remote_size_bytes,
    })
}

pub(crate) async fn connect(app: &AppHandle, database: &Database) -> Result<GoogleDriveStatus, String> {
    let stored = database.gdrive_settings()?;
    let client_id = stored.client_id.trim().to_owned();
    let client_secret = stored.client_secret.trim().to_owned();
    if client_id.is_empty() {
        return Err("Enter your Google OAuth Client ID first.".into());
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("Could not start local OAuth callback server: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let state = make_state_token();

    let auth_url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&state={}",
        percent_encode(&client_id),
        percent_encode(&redirect_uri),
        percent_encode(DRIVE_SCOPE),
        percent_encode(&state),
    );

    app.opener()
        .open_url(&auth_url, None::<&str>)
        .map_err(|_| "Could not open the browser for Google sign-in.".to_owned())?;

    let expected = state.clone();
    let code = tokio::task::spawn_blocking(move || wait_for_oauth_code(listener, expected))
        .await
        .map_err(|_| "OAuth sign-in task failed.".to_owned())??;

    let token = exchange_code(&client_id, &client_secret, &code, &redirect_uri).await?;
    let refresh_token = token.refresh_token.ok_or_else(|| {
        "Google did not return a refresh token. Revoke GameVault in your Google Account and reconnect.".to_owned()
    })?;
    let email = fetch_account_email(&token.access_token).await;
    database.save_gdrive_tokens(&refresh_token, email.as_deref())?;

    let status = get_status(database, true).await?;
    let _ = app.emit("gdrive-status-changed", ());
    Ok(status)
}

pub(crate) async fn backup_now(
    app: &AppHandle,
    database: &Database,
) -> Result<GoogleDriveStatus, String> {
    if SYNC_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Err("A Google Drive backup is already in progress.".into());
    }
    let result = backup_now_inner(app, database).await;
    SYNC_IN_FLIGHT.store(false, Ordering::Release);
    result
}

async fn backup_now_inner(
    app: &AppHandle,
    database: &Database,
) -> Result<GoogleDriveStatus, String> {
    let stored = database.gdrive_settings()?;
    let access_token = refresh_access_token(&stored).await?;

    let db_clone = database.clone();
    let (zip_bytes, _temp_dir) = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, TempDir), String> {
        let vault_dir = archive::vault_directory().map_err(|e| e.to_string())?;
        let temp_dir = TempDir::new_in(&vault_dir).map_err(|e| e.to_string())?;
        let zip_path = temp_dir.path().join(BACKUP_FILE_NAME);
        archive::export(&db_clone, &vault_dir, &zip_path).map_err(|e| e.to_string())?;
        let bytes = std::fs::read(&zip_path).map_err(|e| e.to_string())?;
        Ok((bytes, temp_dir))
    })
    .await
    .map_err(|_| "Failed to export backup archive.".to_owned())??;

    let existing = find_remote_backup(&access_token, stored.file_id.as_deref()).await?;
    let http = client()?;
    let metadata_json = serde_json::json!({
        "name": BACKUP_FILE_NAME,
        "mimeType": "application/zip"
    });
    let metadata_bytes = serde_json::to_vec(&metadata_json).map_err(|e| e.to_string())?;

    let init_req = if let Some(ref file) = existing {
        http.patch(format!("{DRIVE_UPLOAD_URL}/{}", file.id))
            .query(&[("uploadType", "resumable"), ("fields", "id,modifiedTime,size")])
    } else {
        http.post(DRIVE_UPLOAD_URL)
            .query(&[("uploadType", "resumable"), ("fields", "id,modifiedTime,size")])
    };

    let init_resp = init_req
        .bearer_auth(&access_token)
        .header(header::CONTENT_TYPE, "application/json; charset=UTF-8")
        .header("X-Upload-Content-Type", "application/zip")
        .header("X-Upload-Content-Length", zip_bytes.len().to_string())
        .body(metadata_bytes)
        .send()
        .await
        .map_err(|_| "Could not start Google Drive upload.".to_owned())?;

    if !init_resp.status().is_success() {
        return Err(format!(
            "Google Drive refused upload session (HTTP {}).",
            init_resp.status().as_u16()
        ));
    }

    let upload_url = init_resp
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| "Google Drive did not return an upload URL.".to_owned())?;

    let upload_resp = http
        .put(&upload_url)
        .header(header::CONTENT_TYPE, "application/zip")
        .body(zip_bytes)
        .send()
        .await
        .map_err(|_| "Failed while uploading backup to Google Drive.".to_owned())?;

    if !upload_resp.status().is_success() {
        return Err(format!(
            "Google Drive upload failed (HTTP {}).",
            upload_resp.status().as_u16()
        ));
    }

    let resp_bytes = upload_resp
        .bytes()
        .await
        .map_err(|_| "Could not read Google Drive upload response.".to_owned())?;
    let uploaded: DriveFile = serde_json::from_slice(&resp_bytes)
        .map_err(|_| "Google Drive returned invalid upload metadata.".to_owned())?;

    let now_iso = chrono::Utc::now().to_rfc3339();
    database.save_gdrive_backup_state(&uploaded.id, &now_iso)?;
    let _ = app.emit("gdrive-status-changed", ());

    Ok(GoogleDriveStatus {
        client_id: stored.client_id,
        has_client_secret: !stored.client_secret.is_empty(),
        connected: true,
        account_email: stored.account_email,
        auto_backup: stored.auto_backup,
        last_backup_at: Some(now_iso),
        remote_modified_at: uploaded.modified_time,
        remote_size_bytes: uploaded.size.and_then(|s| s.parse::<u64>().ok()),
    })
}

pub(crate) async fn restore_backup(app: &AppHandle, database: &Database) -> Result<(), String> {
    if SYNC_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Err("A Google Drive sync is already in progress.".into());
    }
    let result = restore_backup_inner(app, database).await;
    SYNC_IN_FLIGHT.store(false, Ordering::Release);
    result
}

async fn restore_backup_inner(app: &AppHandle, database: &Database) -> Result<(), String> {
    let stored = database.gdrive_settings()?;
    let access_token = refresh_access_token(&stored).await?;
    let remote = find_remote_backup(&access_token, stored.file_id.as_deref())
        .await?
        .ok_or_else(|| "No GameVault backup was found in Google Drive.".to_owned())?;

    let resp = client()?
        .get(format!("{DRIVE_FILES_URL}/{}", remote.id))
        .query(&[("alt", "media")])
        .bearer_auth(&access_token)
        .send()
        .await
        .map_err(|_| "Could not download backup from Google Drive.".to_owned())?;

    if !resp.status().is_success() {
        return Err(format!(
            "Google Drive download failed (HTTP {}).",
            resp.status().as_u16()
        ));
    }
    if resp.content_length().is_some_and(|len| len > MAX_DOWNLOAD_BYTES) {
        return Err("The Google Drive backup is too large.".into());
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|_| "Could not read backup download from Google Drive.".to_owned())?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err("The Google Drive backup is too large.".into());
    }

    let app_handle = app.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let directory = archive::vault_directory().map_err(|e| e.to_string())?;
        let temp_dir = TempDir::new_in(&directory).map_err(|e| e.to_string())?;
        let zip_path = temp_dir.path().join(BACKUP_FILE_NAME);
        std::fs::write(&zip_path, &bytes).map_err(|e| e.to_string())?;
        archive::stage(&directory, &zip_path).map_err(|e| e.to_string())?;
        if let Err(error) = app_handle.state::<Tracker>().shutdown() {
            archive::cancel(&directory);
            return Err(error);
        }
        app_handle
            .state::<crate::AppLifecycle>()
            .allow_exit
            .store(true, Ordering::Release);
        app_handle.request_restart();
        Ok(())
    })
    .await
    .map_err(|_| "Restore task failed.".to_owned())?
}

pub(crate) fn trigger_auto_backup(app: AppHandle, database: Database) {
    let Ok(stored) = database.gdrive_settings() else {
        return;
    };
    if !stored.auto_backup || stored.refresh_token.is_empty() || stored.client_id.is_empty() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        if let Err(error) = backup_now(&app, &database).await {
            eprintln!("GameVault Google Drive auto-backup: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_oauth_callback_query_and_validates_state() {
        let code = parse_oauth_callback(
            "GET /callback?state=gv123&code=4%2F0AfJohX_test HTTP/1.1",
            "gv123",
        )
        .unwrap();
        assert_eq!(code, "4/0AfJohX_test");

        assert!(parse_oauth_callback("GET /callback?state=wrong&code=abc HTTP/1.1", "gv123").is_err());
        assert!(parse_oauth_callback("GET /callback?error=access_denied HTTP/1.1", "gv123").is_err());
    }

    #[test]
    fn percent_encodes_oauth_parameters() {
        assert_eq!(
            percent_encode("https://www.googleapis.com/auth/drive.file"),
            "https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fdrive.file"
        );
    }
}
