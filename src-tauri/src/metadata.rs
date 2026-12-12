pub(crate) mod catalog;

pub(crate) use catalog::{exact_catalog_match, CatalogCandidate};
use reqwest::{redirect::Policy, Client, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{Mutex, MutexGuard, Semaphore};

const STEAM_STORE: &str = "https://store.steampowered.com";
pub(crate) const ARTWORK_CDN: &str =
    "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps";
pub(crate) const MAX_ARTWORK_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const USER_AGENT: &str = "GameVault/0.1 (Windows Desktop Library)";

pub(crate) struct MetadataService {
    pub(super) artwork: PathBuf,
    client: OnceLock<Client>,
    catalog_client: OnceLock<Client>,
    no_redirect_client: OnceLock<Client>,
    custom_image_client: OnceLock<Client>,
    requests: Semaphore,
    game_updates: [Mutex<()>; 16],
}

#[derive(Serialize)]
pub(crate) struct Candidate {
    pub steam_app_id: u32,
    pub title: String,
    pub tiny_image: Option<String>,
}

pub(crate) struct GameMetadata {
    pub steam_app_id: Option<u32>,
    pub metadata_source: Option<String>,
    pub metadata_id: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub developer: Option<String>,
    pub release_date: Option<String>,
    pub cover_path: Option<String>,
    pub banner_path: Option<String>,
    pub cover_url: Option<String>,
    pub banner_url: Option<String>,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    id: u32,
    name: String,
    tiny_image: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct AppResponse {
    success: bool,
    data: Option<AppDetails>,
}

#[derive(Deserialize)]
pub(super) struct AppDetails {
    pub name: String,
    pub short_description: Option<String>,
    pub header_image: Option<String>,
    pub genres: Option<Vec<Genre>>,
    pub developers: Option<Vec<String>>,
    pub release_date: Option<ReleaseDate>,
}

#[derive(Deserialize)]
pub(super) struct Genre {
    pub description: String,
}

#[derive(Deserialize)]
pub(super) struct ReleaseDate {
    pub date: Option<String>,
}

impl MetadataService {
    pub fn new(artwork: PathBuf) -> Self {
        Self {
            artwork,
            client: OnceLock::new(),
            catalog_client: OnceLock::new(),
            no_redirect_client: OnceLock::new(),
            custom_image_client: OnceLock::new(),
            requests: Semaphore::new(6),
            game_updates: std::array::from_fn(|_| Mutex::new(())),
        }
    }

    pub fn cache_local_banner(&self, game_id: i64, source: &Path) -> Option<String> {
        let meta = std::fs::metadata(source).ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > 20 * 1024 * 1024 {
            return None;
        }
        let bytes = std::fs::read(source).ok()?;
        let ext = detect_image_extension(&bytes)?;
        let destination = self.artwork.join(format!("local_{game_id}_banner.{ext}"));
        save_artwork(&destination, &bytes).ok()?;
        Some(destination.to_string_lossy().into_owned())
    }

    fn client(&self) -> Result<&Client, String> {
        if let Some(client) = self.client.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(2)
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= 4 || !steam_url(attempt.url()) {
                    attempt.error("Unexpected Steam redirect")
                } else {
                    attempt.follow()
                }
            }))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(self.client.get_or_init(|| client))
    }

    pub(super) fn catalog_client(&self) -> Result<&Client, String> {
        if let Some(client) = self.catalog_client.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(2)
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= 4 || !trusted_catalog_url(attempt.url()) {
                    attempt.error("Unexpected catalog redirect")
                } else {
                    attempt.follow()
                }
            }))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(self.catalog_client.get_or_init(|| client))
    }

    pub(super) fn no_redirect_client(&self) -> Result<&Client, String> {
        if let Some(client) = self.no_redirect_client.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(8))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(1)
            .redirect(Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(self.no_redirect_client.get_or_init(|| client))
    }

    pub(super) fn custom_image_client(&self) -> Result<&Client, String> {
        if let Some(client) = self.custom_image_client.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(1)
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= 3 || !safe_public_https_url(attempt.url()) {
                    attempt.error("Unexpected image redirect")
                } else {
                    attempt.follow()
                }
            }))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(self.custom_image_client.get_or_init(|| client))
    }

    pub async fn lock_game(&self, game_id: i64) -> MutexGuard<'_, ()> {
        self.game_updates[(game_id as usize) % self.game_updates.len()]
            .lock()
            .await
    }

    pub async fn search(&self, title: &str) -> Result<Vec<Candidate>, String> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(Vec::new());
        }
        let _slot = self
            .requests
            .acquire()
            .await
            .map_err(|error| error.to_string())?;
        let response = self
            .client()?
            .get(format!("{STEAM_STORE}/api/storesearch/"))
            .query(&[("term", title), ("l", "english"), ("cc", "US")])
            .send()
            .await
            .map_err(|error| format!("Steam search failed. {error}"))?;
        let SearchResponse { items } = steam_json(response).await?;
        let mut seen = HashSet::new();
        Ok(items
            .into_iter()
            .filter(|item| item.kind.as_deref().is_none_or(|kind| kind == "app"))
            .filter_map(|item| {
                let title = item.name.trim();
                if title.is_empty() || item.id == 0 || !seen.insert(item.id) {
                    return None;
                }
                Some(Candidate {
                    steam_app_id: item.id,
                    title: title.into(),
                    tiny_image: item.tiny_image.filter(|url| trusted_url(url).is_some()),
                })
            })
            .collect())
    }

    pub async fn release_years(self: Arc<Self>, app_ids: Vec<u32>) -> HashMap<u32, u16> {
        let mut requests = tokio::task::JoinSet::new();
        for app_id in app_ids.into_iter().take(6) {
            let service = self.clone();
            requests.spawn(async move {
                let year = service
                    .store_details(app_id)
                    .await
                    .ok()
                    .and_then(|details| details.release_date?.date)
                    .and_then(|date| extract_release_year(&date));
                (app_id, year)
            });
        }
        let mut years = HashMap::new();
        while let Some(result) = requests.join_next().await {
            if let Ok((app_id, Some(year))) = result {
                years.insert(app_id, year);
            }
        }
        years
    }

    pub(super) async fn store_details(&self, app_id: u32) -> Result<AppDetails, String> {
        let _slot = self
            .requests
            .acquire()
            .await
            .map_err(|error| error.to_string())?;
        let key = app_id.to_string();
        let response = self
            .client()?
            .get(format!("{STEAM_STORE}/api/appdetails"))
            .query(&[("appids", key.as_str()), ("l", "english"), ("cc", "US")])
            .send()
            .await
            .map_err(|error| format!("Could not retrieve Steam details. {error}"))?;
        let mut apps: HashMap<String, AppResponse> = steam_json(response).await?;
        apps.remove(&key)
            .filter(|app| app.success)
            .and_then(|app| app.data)
            .ok_or_else(|| format!("Steam has no store details for App ID {app_id}."))
    }

    pub async fn details(&self, app_id: u32) -> Result<GameMetadata, String> {
        let details = self.store_details(app_id).await?;
        let _slot = self
            .requests
            .acquire()
            .await
            .map_err(|error| error.to_string())?;
        let title = nonempty(details.name).ok_or("Steam returned a game without a title.")?;
        let root = format!("{ARTWORK_CDN}/{app_id}");
        let cover_2x = format!("{root}/library_600x900_2x.jpg");
        let cover_1x = format!("{root}/library_600x900.jpg");
        let header_default = format!("{root}/header.jpg");
        let banner_hero = format!("{root}/library_hero.jpg");
        let header = details
            .header_image
            .as_deref()
            .unwrap_or(header_default.as_str());
        let cover_urls = [cover_2x.as_str(), cover_1x.as_str(), header];
        let banner_urls = [banner_hero.as_str(), header];
        let (cover, banner) = tokio::join!(
            self.artwork_file(app_id, "cover", &cover_urls),
            self.artwork_file(app_id, "banner", &banner_urls),
        );
        Ok(GameMetadata {
            steam_app_id: Some(app_id),
            metadata_source: Some("Steam".into()),
            metadata_id: Some(app_id.to_string()),
            title,
            description: details.short_description.and_then(|description| {
                nonempty(html_escape::decode_html_entities(&description).into_owned())
            }),
            genres: details
                .genres
                .unwrap_or_default()
                .into_iter()
                .filter_map(|genre| nonempty(genre.description))
                .collect(),
            developer: details
                .developers
                .and_then(|names| nonempty(names.join(", "))),
            release_date: details
                .release_date
                .and_then(|date| date.date)
                .and_then(nonempty),
            cover_path: available_artwork(cover),
            banner_path: available_artwork(banner),
            cover_url: Some(cover_1x),
            banner_url: Some(header.to_owned()),
        })
    }

    async fn artwork_file(
        &self,
        app_id: u32,
        kind: &str,
        urls: &[&str],
    ) -> Result<Option<String>, String> {
        let stem = format!("{app_id}_{kind}");
        if let Some(existing) = self.existing_artwork(&stem).await {
            return Ok(Some(existing));
        }
        let client = self.client()?;
        let mut chosen = None;
        for raw in urls {
            let Some(url) = trusted_url(raw) else {
                continue;
            };
            let response = client
                .get(url)
                .send()
                .await
                .map_err(|error| error.to_string())?;
            if response.status() == StatusCode::NOT_FOUND {
                continue;
            }
            chosen = Some(
                response
                    .error_for_status()
                    .map_err(|error| error.to_string())?,
            );
            break;
        }
        let Some(response) = chosen else {
            return Ok(None);
        };
        let bytes = read_body(response, MAX_ARTWORK_BYTES).await?;
        let Some(ext) = detect_image_extension(&bytes) else {
            return Err("Steam artwork was not a supported image.".into());
        };
        let path = self.artwork.join(format!("{stem}.{ext}"));
        tokio::task::spawn_blocking(move || {
            save_artwork(&path, &bytes).map_err(|error| error.to_string())?;
            Ok(Some(path.to_string_lossy().into_owned()))
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

pub(crate) fn steam_id(value: i64) -> Result<u32, String> {
    u32::try_from(value)
        .ok()
        .filter(|id| *id != 0)
        .ok_or_else(|| "Enter a valid Steam App ID.".into())
}

pub(crate) fn normalized_title(title: &str) -> String {
    title
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn exact_match(title: &str, candidates: &[Candidate]) -> Option<u32> {
    let title = normalized_title(title);
    if title.is_empty() {
        return None;
    }
    let mut matches = candidates
        .iter()
        .filter(|candidate| normalized_title(&candidate.title) == title);
    let id = matches.next()?.steam_app_id;
    matches.next().is_none().then_some(id)
}

pub(crate) fn extract_release_year(text: &str) -> Option<u16> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|part| part.len() == 4)
        .filter_map(|part| part.parse::<u16>().ok())
        .find(|year| (1970..=2035).contains(year))
}

pub(crate) fn detect_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

pub(crate) fn steam_url(url: &Url) -> bool {
    https_clean(url)
        && url.host_str().is_some_and(|host| {
            host == "store.steampowered.com"
                || host.ends_with(".steamstatic.com")
                || host == "steamcdn-a.akamaihd.net"
        })
}

pub(crate) fn trusted_catalog_url(url: &Url) -> bool {
    steam_url(url)
        || (https_clean(url)
            && url.host_str().is_some_and(|host| {
                host == "catalog.gog.com"
                    || host == "api.gog.com"
                    || host == "images.gog.com"
                    || host.ends_with(".gog.com")
                    || host.ends_with(".gog-statics.com")
                    || host == "en.wikipedia.org"
                    || host.ends_with(".wikipedia.org")
                    || host == "upload.wikimedia.org"
                    || host.ends_with(".wikimedia.org")
                    || host == "api.rawg.io"
                    || host == "media.rawg.io"
            }))
}

pub(crate) fn safe_public_https_url(url: &Url) -> bool {
    if !https_clean(url) {
        return false;
    }
    let Some(raw_host) = url.host_str() else {
        return false;
    };
    let bare = raw_host.trim_start_matches('[').trim_end_matches(']');
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            !v4.is_loopback()
                && !v4.is_private()
                && !v4.is_link_local()
                && !v4.is_unspecified()
                && !v4.is_broadcast()
                && v4.octets()[0] != 0
        }
        Ok(IpAddr::V6(v6)) => {
            !v6.is_loopback()
                && !v6.is_unspecified()
                && (v6.segments()[0] & 0xfe00) != 0xfc00
                && (v6.segments()[0] & 0xffc0) != 0xfe80
                && v6
                    .to_ipv4_mapped()
                    .is_none_or(|v4| !v4.is_loopback() && !v4.is_private() && !v4.is_link_local())
        }
        Err(_) => {
            let lower = bare.to_ascii_lowercase();
            lower.contains('.')
                && lower != "localhost"
                && !lower.ends_with(".localhost")
                && !lower.ends_with(".local")
                && !lower.ends_with(".internal")
        }
    }
}

fn https_clean(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

fn trusted_url(value: &str) -> Option<Url> {
    Url::parse(value).ok().filter(steam_url)
}

pub(super) fn nonempty(value: String) -> Option<String> {
    let clean = value.trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

async fn steam_json<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    let response = response
        .error_for_status()
        .map_err(|error| format!("Steam Store request failed. {error}"))?;
    let bytes = read_body(response, MAX_JSON_BYTES).await?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("Steam returned an invalid response. {error}"))
}

pub(crate) async fn read_body(mut response: Response, limit: usize) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err("The response exceeded the size limit.".into());
    }
    let mut buffer = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > limit - buffer.len() {
            return Err("The response exceeded the size limit.".into());
        }
        buffer.extend_from_slice(&chunk);
    }
    Ok(buffer)
}

pub(crate) fn save_artwork(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let directory = path
        .parent()
        .expect("artwork is stored in the cache directory");
    std::fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(bytes)?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn available_artwork(result: Result<Option<String>, String>) -> Option<String> {
    match result {
        Ok(path) => path,
        Err(error) => {
            eprintln!("GameVault artwork: {error}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_lookup_requires_one_exact_title() {
        let candidate = |steam_app_id, title: &str| Candidate {
            steam_app_id,
            title: title.into(),
            tiny_image: None,
        };
        assert_eq!(
            exact_match(
                "Portal 2",
                &[
                    candidate(1, "Portal 2 Soundtrack"),
                    candidate(620, "Portal™ 2")
                ]
            ),
            Some(620)
        );
        assert_eq!(
            exact_match("Portal 2", &[candidate(1, "Portal 2 Soundtrack")]),
            None
        );
        assert_eq!(
            exact_match(
                "Portal 2",
                &[candidate(1, "Portal 2"), candidate(620, "Portal™ 2")]
            ),
            None
        );
    }

    #[test]
    fn validates_public_https_urls_and_image_headers() {
        assert!(safe_public_https_url(
            &Url::parse("https://images.gog-statics.com/cover.jpg").unwrap()
        ));
        assert!(!safe_public_https_url(
            &Url::parse("http://images.gog-statics.com/cover.jpg").unwrap()
        ));
        assert!(!safe_public_https_url(
            &Url::parse("https://127.0.0.1/cover.jpg").unwrap()
        ));
        assert!(!safe_public_https_url(
            &Url::parse("https://192.168.1.10/cover.jpg").unwrap()
        ));
        assert!(!safe_public_https_url(
            &Url::parse("https://localhost/cover.jpg").unwrap()
        ));

        assert_eq!(
            detect_image_extension(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("jpg")
        );
        assert_eq!(detect_image_extension(b"\x89PNG\r\n\x1a\n00"), Some("png"));
        assert_eq!(
            detect_image_extension(b"RIFF\x00\x00\x00\x00WEBP"),
            Some("webp")
        );
        assert_eq!(detect_image_extension(b"<html>not an image"), None);
    }
}
