use super::{
    detect_image_extension, extract_release_year, nonempty, normalized_title, read_body,
    safe_public_https_url, save_artwork, trusted_catalog_url, GameMetadata, MetadataService,
    ARTWORK_CDN, MAX_ARTWORK_BYTES, MAX_JSON_BYTES,
};
use reqwest::{StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const GOG_CATALOG: &str = "https://catalog.gog.com/v1/catalog";
const GOG_API: &str = "https://api.gog.com/products";
const WIKIPEDIA_API: &str = "https://en.wikipedia.org/w/api.php";
const RAWG_API: &str = "https://api.rawg.io/api/games";
const SOURCE_TIMEOUT: Duration = Duration::from_millis(4500);
const DETAIL_TIMEOUT: Duration = Duration::from_millis(2600);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum CatalogSource {
    Steam,
    GOG,
    RAWG,
    Wiki,
}

impl CatalogSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::GOG => "GOG",
            Self::RAWG => "RAWG",
            Self::Wiki => "Wiki",
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::Steam => 0,
            Self::GOG => 1,
            Self::RAWG => 2,
            Self::Wiki => 3,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct CatalogCandidate {
    pub id: String,
    pub source: CatalogSource,
    pub source_id: String,
    pub title: String,
    pub release_year: Option<u16>,
    pub release_date: Option<String>,
    pub developer: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    pub cover_url: Option<String>,
    pub banner_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub steam_app_id: Option<u32>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NameOrText {
    Text(String),
    Named { name: String },
}

impl NameOrText {
    fn into_string(self) -> String {
        match self {
            Self::Text(text) => text,
            Self::Named { name } => name,
        }
    }
}

#[derive(Deserialize)]
struct GogCatalogResponse {
    #[serde(default)]
    products: Vec<GogProduct>,
}

#[derive(Deserialize)]
struct GogProduct {
    #[serde(default)]
    id: serde_json::Value,
    title: Option<String>,
    #[serde(rename = "productType")]
    product_type: Option<String>,
    #[serde(rename = "coverVertical")]
    cover_vertical: Option<String>,
    #[serde(rename = "coverHorizontal")]
    cover_horizontal: Option<String>,
    #[serde(default)]
    screenshots: Vec<String>,
    #[serde(default)]
    genres: Vec<NameOrText>,
    #[serde(default)]
    developers: Vec<NameOrText>,
    #[serde(default, rename = "operatingSystems")]
    operating_systems: Vec<String>,
    #[serde(rename = "releaseDate")]
    release_date: Option<String>,
}

#[derive(Deserialize)]
struct GogProductDetail {
    description: Option<GogDescription>,
}

#[derive(Deserialize)]
struct GogDescription {
    lead: Option<String>,
    full: Option<String>,
}

#[derive(Deserialize)]
struct WikiResponse {
    query: Option<WikiQuery>,
}

#[derive(Deserialize)]
struct WikiQuery {
    #[serde(default)]
    pages: Vec<WikiPage>,
}

#[derive(Deserialize)]
struct WikiPage {
    pageid: Option<u64>,
    #[serde(default)]
    index: u32,
    title: Option<String>,
    extract: Option<String>,
    thumbnail: Option<WikiImage>,
    original: Option<WikiImage>,
    pageprops: Option<WikiPageProps>,
}

#[derive(Deserialize)]
struct WikiImage {
    source: Option<String>,
}

#[derive(Deserialize)]
struct WikiPageProps {
    disambiguation: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawgSearchResponse {
    #[serde(default)]
    results: Vec<RawgGame>,
}

#[derive(Deserialize)]
struct RawgGame {
    id: u64,
    name: Option<String>,
    released: Option<String>,
    background_image: Option<String>,
    #[serde(default)]
    genres: Vec<NameOrText>,
    #[serde(default)]
    platforms: Vec<RawgPlatformSlot>,
}

#[derive(Deserialize)]
struct RawgPlatformSlot {
    platform: Option<RawgPlatform>,
}

#[derive(Deserialize)]
struct RawgPlatform {
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawgGameDetails {
    description_raw: Option<String>,
    description: Option<String>,
    #[serde(default)]
    developers: Vec<NameOrText>,
}

impl MetadataService {
    pub async fn search_catalog(
        self: Arc<Self>,
        query: &str,
        rawg_api_key: Option<&str>,
    ) -> Result<Vec<CatalogCandidate>, String> {
        let clean = query.trim();
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let rawg_key = rawg_api_key.map(str::trim).filter(|key| !key.is_empty());

        let steam_service = self.clone();
        let gog_service = self.clone();
        let wiki_service = self.clone();
        let rawg_service = self.clone();

        let (steam_res, gog_res, wiki_res, rawg_res) = tokio::join!(
            tokio::time::timeout(SOURCE_TIMEOUT, steam_service.search_steam_catalog(clean)),
            tokio::time::timeout(SOURCE_TIMEOUT, gog_service.search_gog_catalog(clean)),
            tokio::time::timeout(SOURCE_TIMEOUT, wiki_service.search_wikipedia_catalog(clean)),
            async {
                match rawg_key {
                    Some(key) => Some(
                        tokio::time::timeout(
                            SOURCE_TIMEOUT,
                            rawg_service.search_rawg_catalog(clean, key),
                        )
                        .await,
                    ),
                    None => None,
                }
            }
        );

        let mut failures = 0usize;
        let mut total_sources = 3usize;
        let mut groups: Vec<Vec<CatalogCandidate>> = Vec::with_capacity(4);

        for (label, outcome) in [("Steam", steam_res), ("GOG", gog_res), ("Wiki", wiki_res)] {
            match outcome {
                Ok(Ok(items)) => groups.push(items),
                Ok(Err(err)) => {
                    failures += 1;
                    eprintln!("GameVault {label} search: {err}");
                }
                Err(_) => {
                    failures += 1;
                    eprintln!("GameVault {label} search timed out.");
                }
            }
        }

        if let Some(outcome) = rawg_res {
            total_sources += 1;
            match outcome {
                Ok(Ok(items)) => groups.push(items),
                Ok(Err(err)) => {
                    failures += 1;
                    eprintln!("GameVault RAWG search: {err}");
                }
                Err(_) => {
                    failures += 1;
                    eprintln!("GameVault RAWG search timed out.");
                }
            }
        }

        if failures == total_sources {
            return Err("Could not reach game catalogs. Check your internet connection.".into());
        }

        Ok(rank_and_merge(clean, groups))
    }

    async fn search_steam_catalog(
        self: Arc<Self>,
        query: &str,
    ) -> Result<Vec<CatalogCandidate>, String> {
        let candidates = self.search(query).await?;
        let top: Vec<_> = candidates.into_iter().take(8).collect();
        let mut detail_tasks = tokio::task::JoinSet::new();
        for item in top.iter().take(5) {
            let service = self.clone();
            let app_id = item.steam_app_id;
            detail_tasks.spawn(async move {
                let details = tokio::time::timeout(DETAIL_TIMEOUT, service.store_details(app_id))
                    .await
                    .ok()
                    .and_then(Result::ok);
                (app_id, details)
            });
        }
        let mut enriched = std::collections::HashMap::new();
        while let Some(Ok((app_id, Some(details)))) = detail_tasks.join_next().await {
            enriched.insert(app_id, details);
        }

        Ok(top
            .into_iter()
            .map(|item| {
                let app_id = item.steam_app_id;
                let root = format!("{ARTWORK_CDN}/{app_id}");
                let cover_url = Some(format!("{root}/library_600x900.jpg"));
                let header_url = format!("{root}/header.jpg");
                let details = enriched.remove(&app_id);
                let release_date = details
                    .as_ref()
                    .and_then(|d| d.release_date.as_ref())
                    .and_then(|r| r.date.clone())
                    .and_then(nonempty);
                let release_year = release_date.as_deref().and_then(extract_release_year);
                let description = details
                    .as_ref()
                    .and_then(|d| d.short_description.as_deref())
                    .map(|desc| html_escape::decode_html_entities(desc).into_owned())
                    .and_then(nonempty);
                let genres = details
                    .as_ref()
                    .and_then(|d| d.genres.as_ref())
                    .map(|list| {
                        list.iter()
                            .filter_map(|g| nonempty(g.description.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let developer = details
                    .as_ref()
                    .and_then(|d| d.developers.as_ref())
                    .and_then(|devs| nonempty(devs.join(", ")));

                CatalogCandidate {
                    id: format!("steam:{app_id}"),
                    source: CatalogSource::Steam,
                    source_id: app_id.to_string(),
                    title: item.title,
                    release_year,
                    release_date,
                    developer,
                    description,
                    genres,
                    platforms: vec!["PC".into()],
                    cover_url,
                    banner_url: Some(header_url.clone()),
                    thumbnail_url: item.tiny_image.or(Some(header_url)),
                    steam_app_id: Some(app_id),
                }
            })
            .collect())
    }

    async fn search_gog_catalog(&self, query: &str) -> Result<Vec<CatalogCandidate>, String> {
        let like_query = format!("like:{query}");
        let response = self
            .catalog_client()?
            .get(GOG_CATALOG)
            .query(&[
                ("limit", "10"),
                ("query", like_query.as_str()),
                ("locale", "en-US"),
            ])
            .send()
            .await
            .map_err(|err| format!("GOG search failed. {err}"))?;
        let GogCatalogResponse { products } = catalog_json(response, "GOG").await?;
        let mut seen = HashSet::new();
        let mut results = Vec::new();
        for product in products {
            if product
                .product_type
                .as_deref()
                .is_some_and(|kind| !matches!(kind, "game" | "pack"))
            {
                continue;
            }
            let Some(title) = product.title.and_then(nonempty) else {
                continue;
            };
            let source_id = value_id(&product.id).unwrap_or_else(|| normalized_title(&title));
            if source_id.is_empty() || !seen.insert(source_id.clone()) {
                continue;
            }
            let vertical = product
                .cover_vertical
                .as_deref()
                .and_then(clean_gog_image_url);
            let horizontal = product
                .cover_horizontal
                .as_deref()
                .and_then(clean_gog_image_url);
            let screenshot = product
                .screenshots
                .iter()
                .find_map(|s| clean_gog_screenshot_url(s));
            let release_date = product.release_date.as_deref().and_then(normalize_gog_date);
            let release_year = release_date.as_deref().and_then(extract_release_year);
            let genres = product
                .genres
                .into_iter()
                .filter_map(|g| nonempty(g.into_string()))
                .collect();
            let developers: Vec<String> = product
                .developers
                .into_iter()
                .filter_map(|d| nonempty(d.into_string()))
                .collect();
            let platforms = if product.operating_systems.is_empty() {
                vec!["PC".into()]
            } else {
                vec!["PC".into()]
            };

            results.push(CatalogCandidate {
                id: format!("gog:{source_id}"),
                source: CatalogSource::GOG,
                source_id,
                title,
                release_year,
                release_date,
                developer: nonempty(developers.join(", ")),
                description: None,
                genres,
                platforms,
                cover_url: vertical.clone().or_else(|| horizontal.clone()),
                banner_url: horizontal.clone().or(screenshot),
                thumbnail_url: vertical.or(horizontal),
                steam_app_id: None,
            });
        }
        Ok(results)
    }

    async fn search_wikipedia_catalog(&self, query: &str) -> Result<Vec<CatalogCandidate>, String> {
        let lower = query.to_ascii_lowercase();
        let gsrsearch = if lower.contains("video game") || lower.contains("game") {
            query.to_owned()
        } else {
            format!("{query} video game")
        };
        let response = self
            .catalog_client()?
            .get(WIKIPEDIA_API)
            .query(&[
                ("action", "query"),
                ("generator", "search"),
                ("gsrsearch", gsrsearch.as_str()),
                ("gsrlimit", "6"),
                ("prop", "pageimages|extracts|pageprops"),
                ("piprop", "thumbnail|original"),
                ("pithumbsize", "600"),
                ("pilicense", "any"),
                ("exintro", "1"),
                ("explaintext", "1"),
                ("exchars", "650"),
                ("exlimit", "max"),
                ("format", "json"),
                ("formatversion", "2"),
            ])
            .send()
            .await
            .map_err(|err| format!("Wikipedia search failed. {err}"))?;
        let WikiResponse { query: wiki_query } = catalog_json(response, "Wikipedia").await?;
        let Some(mut pages) = wiki_query.map(|q| q.pages) else {
            return Ok(Vec::new());
        };
        pages.sort_by_key(|p| p.index);

        let norm_query = normalized_title(query);
        let mut results = Vec::new();
        for page in pages {
            if page
                .pageprops
                .as_ref()
                .and_then(|props| props.disambiguation.as_ref())
                .is_some()
            {
                continue;
            }
            let Some(raw_title) = page.title.and_then(nonempty) else {
                continue;
            };
            if raw_title.starts_with("List of ")
                || raw_title.starts_with("Category:")
                || raw_title.starts_with("Draft:")
            {
                continue;
            }
            let title = clean_wiki_title(&raw_title);
            let extract = page.extract.and_then(nonempty);
            if !looks_like_game(&raw_title, extract.as_deref(), &norm_query) {
                continue;
            }
            let page_id = page
                .pageid
                .map(|id| id.to_string())
                .unwrap_or_else(|| normalized_title(&title));
            let thumb = page
                .thumbnail
                .and_then(|t| t.source)
                .and_then(|u| clean_trusted_url(&u));
            let orig = page
                .original
                .and_then(|o| o.source)
                .and_then(|u| clean_trusted_url(&u));
            let release_year = extract.as_deref().and_then(extract_wiki_year);
            let release_date = release_year.map(|year| year.to_string());
            let cover = thumb.clone().or_else(|| orig.clone());

            results.push(CatalogCandidate {
                id: format!("wiki:{page_id}"),
                source: CatalogSource::Wiki,
                source_id: page_id,
                title,
                release_year,
                release_date,
                developer: extract.as_deref().and_then(extract_wiki_developer),
                description: extract,
                genres: Vec::new(),
                platforms: Vec::new(),
                cover_url: cover.clone(),
                banner_url: orig.or_else(|| cover.clone()),
                thumbnail_url: thumb.or(cover),
                steam_app_id: None,
            });
        }
        Ok(results)
    }

    async fn search_rawg_catalog(
        &self,
        query: &str,
        api_key: &str,
    ) -> Result<Vec<CatalogCandidate>, String> {
        let response = self
            .no_redirect_client()?
            .get(RAWG_API)
            .query(&[("key", api_key), ("search", query), ("page_size", "8")])
            .send()
            .await
            .map_err(|err| format!("RAWG search failed. {err}"))?;
        let RawgSearchResponse { results } = catalog_json(response, "RAWG").await?;
        let mut out = Vec::new();
        for game in results {
            let Some(title) = game.name.and_then(nonempty) else {
                continue;
            };
            let source_id = game.id.to_string();
            let image = game
                .background_image
                .and_then(|url| clean_trusted_url(&url));
            let release_date = game.released.and_then(nonempty);
            let release_year = release_date.as_deref().and_then(extract_release_year);
            let genres = game
                .genres
                .into_iter()
                .filter_map(|g| nonempty(g.into_string()))
                .collect();
            let platforms = game
                .platforms
                .into_iter()
                .filter_map(|slot| slot.platform?.name.and_then(nonempty))
                .take(3)
                .collect();

            out.push(CatalogCandidate {
                id: format!("rawg:{source_id}"),
                source: CatalogSource::RAWG,
                source_id,
                title,
                release_year,
                release_date,
                developer: None,
                description: None,
                genres,
                platforms,
                cover_url: image.clone(),
                banner_url: image.clone(),
                thumbnail_url: image,
                steam_app_id: None,
            });
        }
        Ok(out)
    }

    pub async fn resolve_catalog_metadata(
        &self,
        candidate: &CatalogCandidate,
        rawg_api_key: Option<&str>,
    ) -> Result<GameMetadata, String> {
        if let Some(app_id) = candidate.steam_app_id {
            if let Ok(details) = self.details(app_id).await {
                return Ok(details);
            }
        }

        let title = nonempty(candidate.title.clone()).ok_or("Enter a game title.")?;
        let mut description = candidate.description.clone().and_then(nonempty);
        let mut developer = candidate.developer.clone().and_then(nonempty);

        match candidate.source {
            CatalogSource::GOG if description.is_none() => {
                if let Some(gog_desc) = self.fetch_gog_description(&candidate.source_id).await {
                    description = Some(gog_desc);
                }
            }
            CatalogSource::RAWG => {
                if let Some(key) = rawg_api_key.map(str::trim).filter(|k| !k.is_empty()) {
                    if let Some((rawg_desc, rawg_dev)) =
                        self.fetch_rawg_details(&candidate.source_id, key).await
                    {
                        if description.is_none() {
                            description = rawg_desc;
                        }
                        if developer.is_none() {
                            developer = rawg_dev;
                        }
                    }
                }
            }
            _ => {}
        }

        let prefix = format!(
            "{}_{}",
            candidate.source.as_str().to_ascii_lowercase(),
            safe_stem(&candidate.source_id)
        );
        let cover_stem = format!("{prefix}_cover");
        let banner_stem = format!("{prefix}_banner");

        let (cover_path, banner_path) = tokio::join!(
            self.download_catalog_artwork(
                &cover_stem,
                candidate.cover_url.as_deref(),
                candidate.thumbnail_url.as_deref(),
            ),
            self.download_catalog_artwork(&banner_stem, candidate.banner_url.as_deref(), None),
        );

        let public_cover_url = candidate
            .cover_url
            .as_deref()
            .or(candidate.thumbnail_url.as_deref())
            .and_then(clean_trusted_url);
        let public_banner_url = candidate.banner_url.as_deref().and_then(clean_trusted_url);

        Ok(GameMetadata {
            steam_app_id: candidate.steam_app_id,
            metadata_source: Some(candidate.source.as_str().into()),
            metadata_id: nonempty(candidate.source_id.clone()),
            title,
            description,
            genres: candidate.genres.clone(),
            developer,
            release_date: candidate
                .release_date
                .clone()
                .and_then(nonempty)
                .or_else(|| candidate.release_year.map(|year| year.to_string())),
            cover_path,
            banner_path,
            cover_url: public_cover_url,
            banner_url: public_banner_url,
        })
    }

    async fn fetch_gog_description(&self, product_id: &str) -> Option<String> {
        if !product_id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let client = self.catalog_client().ok()?;
        let response = tokio::time::timeout(
            DETAIL_TIMEOUT,
            client
                .get(format!("{GOG_API}/{product_id}"))
                .query(&[("expand", "description"), ("locale", "en-US")])
                .send(),
        )
        .await
        .ok()?
        .ok()?;
        let detail: GogProductDetail = catalog_json(response, "GOG").await.ok()?;
        let desc = detail.description?;
        desc.lead
            .as_deref()
            .and_then(|text| nonempty(strip_html_tags(text)))
            .or_else(|| {
                desc.full
                    .as_deref()
                    .and_then(|text| nonempty(strip_html_tags(text)))
            })
    }

    async fn fetch_rawg_details(
        &self,
        rawg_id: &str,
        api_key: &str,
    ) -> Option<(Option<String>, Option<String>)> {
        if !rawg_id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let client = self.no_redirect_client().ok()?;
        let response = tokio::time::timeout(
            DETAIL_TIMEOUT,
            client
                .get(format!("{RAWG_API}/{rawg_id}"))
                .query(&[("key", api_key)])
                .send(),
        )
        .await
        .ok()?
        .ok()?;
        let details: RawgGameDetails = catalog_json(response, "RAWG").await.ok()?;
        let description = details.description_raw.and_then(nonempty).or_else(|| {
            details
                .description
                .as_deref()
                .map(strip_html_tags)
                .and_then(nonempty)
        });
        let devs: Vec<String> = details
            .developers
            .into_iter()
            .filter_map(|d| nonempty(d.into_string()))
            .collect();
        let developer = nonempty(devs.join(", "));
        Some((description, developer))
    }

    async fn download_catalog_artwork(
        &self,
        stem: &str,
        primary_url: Option<&str>,
        fallback_url: Option<&str>,
    ) -> Option<String> {
        if let Some(existing) = self.existing_artwork(stem).await {
            return Some(existing);
        }
        for candidate in [primary_url, fallback_url].into_iter().flatten() {
            let Some(url) = Url::parse(candidate).ok().filter(trusted_catalog_url) else {
                continue;
            };
            if let Ok(Some(saved)) = self.fetch_and_save_artwork(stem, url, false).await {
                return Some(saved);
            }
        }
        None
    }

    pub async fn import_custom_cover(
        &self,
        source: &str,
    ) -> Result<(Option<String>, Option<String>), String> {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return Ok((None, None));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let stem = format!("manual_{stamp}_cover");

        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            let url = Url::parse(trimmed)
                .ok()
                .filter(safe_public_https_url)
                .ok_or_else(|| {
                    "Enter a valid HTTPS image URL or select a local image file.".to_owned()
                })?;
            let public_url = url.to_string();
            let saved = self
                .fetch_and_save_artwork(&stem, url, true)
                .await?
                .ok_or_else(|| "Could not download the cover image from that URL.".to_owned())?;
            return Ok((Some(saved), Some(public_url)));
        }

        let local_path = Path::new(trimmed);
        if !local_path.is_absolute() || trimmed.contains('\0') {
            return Err("Enter a valid HTTPS image URL or select a local image file.".into());
        }
        let metadata = tokio::fs::metadata(local_path)
            .await
            .map_err(|_| "The selected image file could not be read.")?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("The selected image file could not be read.".into());
        }
        if metadata.len() > MAX_ARTWORK_BYTES as u64 {
            return Err("The selected image exceeds the 16 MB size limit.".into());
        }
        let bytes = tokio::fs::read(local_path)
            .await
            .map_err(|_| "The selected image file could not be read.")?;
        let ext =
            detect_image_extension(&bytes).ok_or("Choose a valid JPG, PNG, or WebP image.")?;
        let dest = self.artwork.join(format!("{stem}.{ext}"));
        let saved = tokio::task::spawn_blocking(move || {
            save_artwork(&dest, &bytes).map_err(|err| err.to_string())?;
            Ok::<_, String>(dest.to_string_lossy().into_owned())
        })
        .await
        .map_err(|err| err.to_string())??;
        Ok((Some(saved), None))
    }

    pub(super) async fn existing_artwork(&self, stem: &str) -> Option<String> {
        for ext in ["jpg", "png", "webp"] {
            let path = self.artwork.join(format!("{stem}.{ext}"));
            if tokio::fs::metadata(&path)
                .await
                .is_ok_and(|file| file.is_file() && file.len() > 0)
            {
                return Some(path.to_string_lossy().into_owned());
            }
        }
        None
    }

    pub(super) async fn fetch_and_save_artwork(
        &self,
        stem: &str,
        url: Url,
        public_custom: bool,
    ) -> Result<Option<String>, String> {
        let client = if public_custom {
            self.custom_image_client()?
        } else {
            self.catalog_client()?
        };
        let response = client
            .get(url)
            .send()
            .await
            .map_err(|err| format!("Could not download image. {err}"))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response = response
            .error_for_status()
            .map_err(|err| format!("Could not download image. {err}"))?;
        let bytes = read_body(response, MAX_ARTWORK_BYTES).await?;
        let Some(ext) = detect_image_extension(&bytes) else {
            return Err("Choose a valid JPG, PNG, or WebP image.".into());
        };
        let path = self.artwork.join(format!("{stem}.{ext}"));
        tokio::task::spawn_blocking(move || {
            save_artwork(&path, &bytes).map_err(|err| err.to_string())?;
            Ok(Some(path.to_string_lossy().into_owned()))
        })
        .await
        .map_err(|err| err.to_string())?
    }
}

pub(crate) fn exact_catalog_match<'a>(
    title: &str,
    candidates: &'a [CatalogCandidate],
) -> Option<&'a CatalogCandidate> {
    let target = normalized_title(title);
    if target.is_empty() {
        return None;
    }
    for source in [
        CatalogSource::Steam,
        CatalogSource::GOG,
        CatalogSource::RAWG,
        CatalogSource::Wiki,
    ] {
        let mut matches = candidates
            .iter()
            .filter(|c| c.source == source && normalized_title(&c.title) == target);
        if let Some(first) = matches.next() {
            if matches.next().is_none() {
                return Some(first);
            }
        }
    }
    None
}

fn rank_and_merge(query: &str, groups: Vec<Vec<CatalogCandidate>>) -> Vec<CatalogCandidate> {
    let norm_query = normalized_title(query);
    let mut scored: Vec<(u8, u8, usize, CatalogCandidate)> = Vec::new();
    for group in groups {
        for (idx, candidate) in group.into_iter().enumerate() {
            let norm_title = normalized_title(&candidate.title);
            let relevance = if !norm_query.is_empty() && norm_title == norm_query {
                0
            } else if !norm_query.is_empty() && norm_title.starts_with(&norm_query) {
                1
            } else if !norm_query.is_empty() && norm_title.contains(&norm_query) {
                2
            } else {
                3
            };
            let priority = candidate.source.priority();
            scored.push((relevance, priority, idx, candidate));
        }
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| {
            if a.0 <= 1 {
                a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2))
            } else {
                a.2.cmp(&b.2).then_with(|| a.1.cmp(&b.1))
            }
        })
    });
    scored.into_iter().take(18).map(|item| item.3).collect()
}

async fn catalog_json<T: DeserializeOwned>(
    response: reqwest::Response,
    label: &str,
) -> Result<T, String> {
    let response = response
        .error_for_status()
        .map_err(|err| format!("{label} request failed. {err}"))?;
    let bytes = read_body(response, MAX_JSON_BYTES).await?;
    serde_json::from_slice(&bytes).map_err(|err| format!("{label} returned invalid JSON. {err}"))
}

fn value_id(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => nonempty(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn safe_stem(id: &str) -> String {
    let clean: String = id
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        .take(64)
        .map(char::from)
        .collect();
    if clean.is_empty() {
        "item".into()
    } else {
        clean
    }
}

fn clean_trusted_url(raw: &str) -> Option<String> {
    let normalized = if let Some(rest) = raw.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        raw.to_owned()
    };
    let url = Url::parse(&normalized).ok()?;
    trusted_catalog_url(&url).then(|| url.into())
}

fn clean_gog_image_url(raw: &str) -> Option<String> {
    let replaced = raw.replace("_{formatter}", "").replace("{formatter}", "");
    clean_trusted_url(&replaced)
}

fn clean_gog_screenshot_url(raw: &str) -> Option<String> {
    let replaced = if raw.contains("{formatter}") {
        raw.replace("_{formatter}", "_ggvgl_2x")
            .replace("{formatter}", "ggvgl_2x")
    } else {
        raw.to_owned()
    };
    clean_trusted_url(&replaced)
}

fn normalize_gog_date(raw: &str) -> Option<String> {
    let date_part = raw.trim().split('T').next()?.trim();
    if date_part.is_empty() {
        return None;
    }
    Some(date_part.replace('.', "-"))
}

fn clean_wiki_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((prefix, suffix)) = trimmed.rsplit_once(" (") {
        let lower = suffix.to_ascii_lowercase();
        if lower == "video game)"
            || (lower.ends_with(" video game)")
                && lower[..lower.len() - " video game)".len()]
                    .bytes()
                    .all(|b| b.is_ascii_digit()))
        {
            return prefix.trim().to_owned();
        }
    }
    trimmed.to_owned()
}

fn looks_like_game(raw_title: &str, extract: Option<&str>, norm_query: &str) -> bool {
    let lower_title = raw_title.to_ascii_lowercase();
    if lower_title.contains("video game") {
        return true;
    }
    if let Some(text) = extract {
        let intro = text
            .chars()
            .take(320)
            .collect::<String>()
            .to_ascii_lowercase();
        if [
            "video game",
            "computer game",
            "arcade game",
            "role-playing game",
            "platform game",
            "platformer",
            "action game",
            "adventure game",
            "strategy game",
            "puzzle game",
            "fighting game",
            "racing game",
            "simulation game",
            "shooter",
            "expansion pack",
            "visual novel",
        ]
        .iter()
        .any(|marker| intro.contains(marker))
        {
            return true;
        }
    }
    !norm_query.is_empty() && normalized_title(raw_title) == norm_query
}

fn extract_wiki_year(extract: &str) -> Option<u16> {
    let first_sentence = extract.split(". ").next().unwrap_or(extract);
    for marker in [" is a ", " is an ", " was released in ", " released in "] {
        if let Some((_, after)) = first_sentence.split_once(marker) {
            if let Some(year) = extract_release_year(after) {
                return Some(year);
            }
        }
    }
    extract_release_year(first_sentence)
}

fn extract_wiki_developer(extract: &str) -> Option<String> {
    let first_sentence = extract.split(". ").next().unwrap_or(extract);
    let (_, after) = first_sentence.split_once("developed by ")?;
    let end = [
        " and published by",
        " for the ",
        " for ",
        ", published",
        ", and ",
        ".",
    ]
    .iter()
    .filter_map(|sep| after.find(sep))
    .min()
    .unwrap_or(after.len());
    let studio = after[..end].trim().trim_end_matches(',');
    (studio.len() <= 60)
        .then(|| nonempty(studio.to_owned()))
        .flatten()
}

pub(crate) fn strip_html_tags(input: &str) -> String {
    let mut raw = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut tag_name = String::new();
    for ch in input.chars() {
        if ch == '<' {
            in_tag = true;
            tag_name.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let lower = tag_name.trim().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "br" | "br/" | "br /" | "/p" | "/div" | "/li"
            ) {
                raw.push('\n');
            }
        } else if in_tag {
            if tag_name.len() < 12 {
                tag_name.push(ch);
            }
        } else {
            raw.push(ch);
        }
    }
    let decoded = html_escape::decode_html_entities(&raw);
    let lines: Vec<&str> = decoded
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_wikipedia_titles_and_extracts_year_and_developer() {
        assert_eq!(clean_wiki_title("Bloodborne (video game)"), "Bloodborne");
        assert_eq!(
            clean_wiki_title("God of War (2018 video game)"),
            "God of War"
        );
        assert_eq!(
            clean_wiki_title("Super Mario Odyssey"),
            "Super Mario Odyssey"
        );

        let intro = "Metro 2033 is a 2010 first-person shooter survival horror video game developed by 4A Games and published by THQ.";
        assert_eq!(extract_wiki_year(intro), Some(2010));
        assert_eq!(extract_wiki_developer(intro).as_deref(), Some("4A Games"));
    }

    #[test]
    fn parses_gog_and_rawg_payloads_and_ranks_exact_matches_first() {
        let gog: GogCatalogResponse = serde_json::from_str(
            r#"{
                "products": [{
                    "id": "1207658924",
                    "title": "Diablo + Hellfire",
                    "productType": "game",
                    "coverVertical": "https://images.gog-statics.com/abc_{formatter}.png",
                    "coverHorizontal": "https://images.gog-statics.com/def.jpg",
                    "genres": [{"name": "Role-playing"}, "Action"],
                    "developers": ["Blizzard Entertainment"],
                    "releaseDate": "1996.12.31"
                }]
            }"#,
        )
        .unwrap();
        assert_eq!(gog.products.len(), 1);
        assert_eq!(
            clean_gog_image_url(gog.products[0].cover_vertical.as_deref().unwrap()).as_deref(),
            Some("https://images.gog-statics.com/abc.png")
        );
        assert_eq!(
            normalize_gog_date(gog.products[0].release_date.as_deref().unwrap()).as_deref(),
            Some("1996-12-31")
        );

        let make = |source: CatalogSource, title: &str| CatalogCandidate {
            id: format!("{}:{title}", source.as_str()),
            source,
            source_id: "1".into(),
            title: title.into(),
            release_year: Some(2017),
            release_date: None,
            developer: None,
            description: None,
            genres: Vec::new(),
            platforms: Vec::new(),
            cover_url: None,
            banner_url: None,
            thumbnail_url: None,
            steam_app_id: None,
        };
        let ranked = rank_and_merge(
            "Super Mario Odyssey",
            vec![
                vec![make(CatalogSource::Steam, "Super Odyssey Space")],
                vec![make(CatalogSource::Wiki, "Super Mario Odyssey")],
            ],
        );
        assert_eq!(ranked[0].source, CatalogSource::Wiki);
        assert_eq!(ranked[0].title, "Super Mario Odyssey");
    }

    #[test]
    fn strips_html_and_decodes_entities() {
        let html = "<p>Lead &amp; summary.<br>Second line.</p>";
        assert_eq!(strip_html_tags(html), "Lead & summary.\n\nSecond line.");
    }
}
