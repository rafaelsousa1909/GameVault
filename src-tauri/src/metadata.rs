use reqwest::{redirect::Policy, Client, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{Mutex, MutexGuard, Semaphore};

const STEAM_STORE: &str = "https://store.steampowered.com";
const ARTWORK_CDN: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps";
const MAX_ARTWORK_BYTES: usize = 16 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;

pub(crate) struct MetadataService {
    artwork: PathBuf,
    client: OnceLock<Client>,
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
    pub steam_app_id: u32,
    pub title: String,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub developer: Option<String>,
    pub release_date: Option<String>,
    pub cover_path: Option<String>,
    pub banner_path: Option<String>,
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
struct AppDetails {
    name: String,
    short_description: Option<String>,
    header_image: Option<String>,
    genres: Option<Vec<Genre>>,
    developers: Option<Vec<String>>,
    release_date: Option<ReleaseDate>,
}

#[derive(Deserialize)]
struct Genre {
    description: String,
}

#[derive(Deserialize)]
struct ReleaseDate {
    date: Option<String>,
}

impl MetadataService {
    pub fn new(artwork: PathBuf) -> Self {
        Self {
            artwork,
            client: OnceLock::new(),
            requests: Semaphore::new(3),
            game_updates: std::array::from_fn(|_| Mutex::new(())),
        }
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
            .pool_max_idle_per_host(1)
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= 4 || !steam_url(attempt.url()) {
                    attempt.error("Unexpected Steam redirect")
                } else {
                    attempt.follow()
                }
            }))
            .user_agent("GameVault/0.1")
            .build()
            .map_err(|error| error.to_string())?;
        Ok(self.client.get_or_init(|| client))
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
                    .and_then(|date| {
                        date.split(|c: char| !c.is_ascii_digit())
                            .find(|part| part.len() == 4)?
                            .parse::<u16>()
                            .ok()
                    });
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

    async fn store_details(&self, app_id: u32) -> Result<AppDetails, String> {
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
        let cover_url = format!("{root}/library_600x900_2x.jpg");
        let banner_url = format!("{root}/library_hero.jpg");
        let (cover, banner) = tokio::join!(
            self.artwork_file(app_id, "cover", &cover_url, details.header_image.as_deref()),
            self.artwork_file(app_id, "banner", &banner_url, None),
        );
        Ok(GameMetadata {
            steam_app_id: app_id,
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
        })
    }

    async fn artwork_file(
        &self,
        app_id: u32,
        kind: &str,
        url: &str,
        fallback: Option<&str>,
    ) -> Result<Option<String>, String> {
        let path = self.artwork.join(format!("{app_id}_{kind}.jpg"));
        if tokio::fs::metadata(&path)
            .await
            .is_ok_and(|file| file.is_file() && file.len() > 0)
        {
            return Ok(Some(path.to_string_lossy().into_owned()));
        }
        let client = self.client()?;
        let mut response = client
            .get(url)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if response.status() == StatusCode::NOT_FOUND {
            let Some(fallback) = fallback.and_then(trusted_url) else {
                return Ok(None);
            };
            response = client
                .get(fallback)
                .send()
                .await
                .map_err(|error| error.to_string())?;
        }
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response = response
            .error_for_status()
            .map_err(|error| error.to_string())?;
        let bytes = read_body(response, MAX_ARTWORK_BYTES).await?;
        if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Err("Steam artwork was not a JPEG image.".into());
        }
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

pub(crate) fn steam_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            host == "store.steampowered.com"
                || host.ends_with(".steamstatic.com")
                || host == "steamcdn-a.akamaihd.net"
        })
}

fn trusted_url(value: &str) -> Option<Url> {
    Url::parse(value).ok().filter(steam_url)
}

fn nonempty(value: String) -> Option<String> {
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
        return Err("The Steam response exceeded the size limit.".into());
    }
    let mut buffer = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > limit - buffer.len() {
            return Err("The Steam response exceeded the size limit.".into());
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
            eprintln!("GameVault Steam artwork: {error}");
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
}
