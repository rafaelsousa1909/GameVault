use crate::metadata::{detect_image_extension, normalized_title, read_body, save_artwork};
use reqwest::{redirect::Policy, Client, StatusCode, Url};
use serde::Deserialize;
use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::Semaphore;

const PSNTL_BASE: &str = "https://psntrophyleaders.com";
const PSNPROFILES_BASE: &str = "https://psnprofiles.com";
const RAWG_GAMES_API: &str = "https://api.rawg.io/api/games";
const USER_AGENT: &str = "GameVault/0.1 (Windows Desktop Library)";
const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
const MAX_ICON_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct ExternalAchievement {
    pub api_name: String,
    pub title: String,
    pub description: Option<String>,
    pub icon_url: Option<String>,
    pub grade: Option<String>,
    pub rarity: Option<String>,
    pub source: &'static str,
}

#[derive(Deserialize)]
struct PsntlAutocomplete {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    data: Option<Vec<PsntlGame>>,
}

#[derive(Clone, Debug, Deserialize)]
struct PsntlGame {
    #[serde(default)]
    display_title: String,
    #[serde(default)]
    sort_title: String,
    #[serde(default)]
    platform: serde_json::Value,
    #[serde(default)]
    num_played: Option<String>,
}

impl PsntlGame {
    fn is_ps3(&self) -> bool {
        let mask = match &self.platform {
            serde_json::Value::Number(n) => n.as_u64().unwrap_or(0),
            serde_json::Value::String(s) => s.trim().parse::<u64>().unwrap_or(0),
            _ => 0,
        };
        (mask & 1) == 1 || self.sort_title.ends_with("-ps3")
    }

    fn players_count(&self) -> u64 {
        self.num_played
            .as_deref()
            .and_then(|raw| raw.replace(',', "").trim().parse::<u64>().ok())
            .unwrap_or(0)
    }
}

#[derive(Deserialize)]
struct RawgSearchList {
    #[serde(default)]
    results: Vec<RawgSearchEntry>,
}

#[derive(Deserialize)]
struct RawgSearchEntry {
    id: u64,
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawgAchievementsPage {
    next: Option<String>,
    #[serde(default)]
    results: Vec<RawgAchievementEntry>,
}

#[derive(Deserialize)]
struct RawgAchievementEntry {
    id: u64,
    name: Option<String>,
    description: Option<String>,
    image: Option<String>,
    percent: Option<serde_json::Value>,
}

pub(crate) struct TrophyClient {
    web: OnceLock<Client>,
    no_redirect: OnceLock<Client>,
    icon_slots: Arc<Semaphore>,
}

impl TrophyClient {
    pub fn new() -> Self {
        Self {
            web: OnceLock::new(),
            no_redirect: OnceLock::new(),
            icon_slots: Arc::new(Semaphore::new(6)),
        }
    }

    fn web_client(&self) -> Result<&Client, String> {
        if let Some(client) = self.web.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(2)
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= 3 || !trusted_trophy_host(attempt.url()) {
                    attempt.error("Unexpected trophy host redirect")
                } else {
                    attempt.follow()
                }
            }))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| "Could not initialize the trophy HTTP client.")?;
        Ok(self.web.get_or_init(|| client))
    }

    fn api_client(&self) -> Result<&Client, String> {
        if let Some(client) = self.no_redirect.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(1)
            .redirect(Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| "Could not initialize the achievement API client.")?;
        Ok(self.no_redirect.get_or_init(|| client))
    }

    pub async fn fetch_for_game(
        &self,
        title: &str,
        prefer_ps3: bool,
        skip_psn: bool,
        metadata_source: Option<&str>,
        metadata_id: Option<&str>,
        rawg_api_key: Option<&str>,
    ) -> Result<Vec<ExternalAchievement>, String> {
        let clean = title.trim();
        if clean.is_empty() {
            return Ok(Vec::new());
        }

        // 1. Query PlayStation Trophy Databases (PSNTrophyLeaders JSON+HTML, plus PSNProfiles fallback),
        //    unless this title is a local Xbox / LarpCity build.
        let mut failed = false;
        if !skip_psn {
            match self.fetch_psn_trophies(clean, prefer_ps3).await {
                Ok(trophies) if !trophies.is_empty() => return Ok(trophies),
                Ok(_) => {}
                Err(_) => failed = true,
            }

            match self.fetch_psnprofiles_fallback(clean).await {
                Ok(items) if !items.is_empty() => return Ok(items),
                Ok(_) => {}
                Err(_) => failed = true,
            }
        }

        // 2. Query optional RAWG achievements for cross-platform / PC / Xbox / GOG titles.
        if let Some(key) = rawg_api_key.map(str::trim).filter(|k| !k.is_empty()) {
            let known_rawg_id = (metadata_source == Some("RAWG"))
                .then_some(metadata_id)
                .flatten()
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
            match self
                .fetch_rawg_achievements(clean, known_rawg_id, key)
                .await
            {
                Ok(items) if !items.is_empty() => return Ok(items),
                Ok(_) => {}
                Err(_) => failed = true,
            }
        }

        if failed {
            return Err("Could not check achievement providers. Try syncing again.".into());
        }
        Ok(Vec::new())
    }

    async fn fetch_psn_trophies(
        &self,
        title: &str,
        prefer_ps3: bool,
    ) -> Result<Vec<ExternalAchievement>, String> {
        let client = self.web_client()?;
        let mut variants = vec![title.to_owned()];
        let ascii_clean: String = title
            .replace(['™', '®', '’'], "'")
            .chars()
            .filter(|c| c.is_ascii())
            .collect();
        if !ascii_clean.trim().is_empty() && ascii_clean.trim() != title {
            variants.push(ascii_clean.trim().to_owned());
        }
        if let Some((prefix, _)) = title.split_once(':') {
            if prefix.trim().len() >= 4 {
                variants.push(prefix.trim().to_owned());
            }
        }

        let mut matched_slug: Option<String> = None;
        for query in variants {
            let body = format!("search_char={}", form_urlencode(&query));
            let response = client
                .post(format!("{PSNTL_BASE}/game/autocomplete"))
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body)
                .send()
                .await
                .map_err(|err| err.to_string())?;
            if !response.status().is_success() {
                continue;
            }
            let bytes = read_body(response, MAX_HTML_BYTES).await?;
            let Ok(parsed) = serde_json::from_slice::<PsntlAutocomplete>(&bytes) else {
                continue;
            };
            if !parsed.success {
                continue;
            }
            if let Some(candidates) = parsed.data {
                if let Some(chosen) = select_best_psn_match(title, prefer_ps3, &candidates) {
                    if valid_slug(&chosen.sort_title) {
                        matched_slug = Some(chosen.sort_title.clone());
                        break;
                    }
                }
            }
        }

        let Some(slug) = matched_slug else {
            return Ok(Vec::new());
        };
        let response = client
            .get(format!("{PSNTL_BASE}/game/view/{slug}"))
            .send()
            .await
            .map_err(|err| err.to_string())?;
        if !response.status().is_success() {
            return Ok(Vec::new());
        }
        let bytes = read_body(response, MAX_HTML_BYTES).await?;
        let html = String::from_utf8_lossy(&bytes);
        Ok(parse_psntl_trophy_html(&html))
    }

    async fn fetch_psnprofiles_fallback(
        &self,
        title: &str,
    ) -> Result<Vec<ExternalAchievement>, String> {
        let client = self.web_client()?;
        let response = client
            .get(format!("{PSNPROFILES_BASE}/search/games"))
            .query(&[("q", title)])
            .send()
            .await
            .map_err(|err| err.to_string())?;
        // Never attempt to solve or bypass challenges; quietly return empty if non-200.
        if response.status() != StatusCode::OK {
            return Ok(Vec::new());
        }
        let bytes = read_body(response, MAX_HTML_BYTES).await?;
        let search_html = String::from_utf8_lossy(&bytes);
        let Some(path) = match_psnprofiles_search(&search_html, title) else {
            return Ok(Vec::new());
        };
        let page_resp = client
            .get(format!("{PSNPROFILES_BASE}{path}"))
            .send()
            .await
            .map_err(|err| err.to_string())?;
        if page_resp.status() != StatusCode::OK {
            return Ok(Vec::new());
        }
        let page_bytes = read_body(page_resp, MAX_HTML_BYTES).await?;
        let page_html = String::from_utf8_lossy(&page_bytes);
        Ok(parse_psnprofiles_trophy_html(&page_html))
    }

    async fn fetch_rawg_achievements(
        &self,
        title: &str,
        known_id: Option<&str>,
        api_key: &str,
    ) -> Result<Vec<ExternalAchievement>, String> {
        let client = self.api_client()?;
        let game_id = match known_id {
            Some(id) => id.to_owned(),
            None => {
                let resp = client
                    .get(RAWG_GAMES_API)
                    .query(&[("key", api_key), ("search", title), ("page_size", "6")])
                    .send()
                    .await
                    .map_err(|err| err.to_string())?;
                if !resp.status().is_success() {
                    return Ok(Vec::new());
                }
                let bytes = read_body(resp, MAX_HTML_BYTES).await?;
                let list: RawgSearchList =
                    serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
                let norm_target = normalized_title(title);
                let Some(found) = list.results.into_iter().find(|entry| {
                    entry
                        .name
                        .as_deref()
                        .is_some_and(|n| normalized_title(n) == norm_target)
                }) else {
                    return Ok(Vec::new());
                };
                found.id.to_string()
            }
        };

        let mut achievements = Vec::new();
        for page in ["1", "2"] {
            let resp = client
                .get(format!("{RAWG_GAMES_API}/{game_id}/achievements"))
                .query(&[("key", api_key), ("page_size", "40"), ("page", page)])
                .send()
                .await
                .map_err(|err| err.to_string())?;
            if !resp.status().is_success() {
                break;
            }
            let bytes = read_body(resp, MAX_HTML_BYTES).await?;
            let parsed: RawgAchievementsPage =
                serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
            for entry in parsed.results {
                let Some(name) = entry
                    .name
                    .map(|n| n.trim().to_owned())
                    .filter(|n| !n.is_empty())
                else {
                    continue;
                };
                let description = entry
                    .description
                    .map(|d| d.trim().to_owned())
                    .filter(|d| !d.is_empty());
                let icon_url = entry.image.and_then(|u| clean_icon_url(&u));
                let rarity = entry.percent.and_then(|val| match val {
                    serde_json::Value::String(s) if !s.trim().is_empty() => {
                        Some(format!("{}%", s.trim().trim_end_matches('%')))
                    }
                    serde_json::Value::Number(n) => Some(format!("{n}%")),
                    _ => None,
                });
                achievements.push(ExternalAchievement {
                    api_name: format!("rawg:{}", entry.id),
                    title: name,
                    description,
                    icon_url,
                    grade: None,
                    rarity,
                    source: "community",
                });
            }
            if parsed.next.is_none() {
                break;
            }
        }
        Ok(achievements)
    }

    pub async fn cache_icons(
        &self,
        cache_dir: &Path,
        game_id: i64,
        entries: &[ExternalAchievement],
    ) -> Vec<Option<String>> {
        let Ok(client) = self.web_client().cloned() else {
            return vec![None; entries.len()];
        };
        let mut tasks = tokio::task::JoinSet::new();
        for (idx, entry) in entries.iter().enumerate() {
            let Some(raw_url) = entry.icon_url.clone() else {
                continue;
            };
            let slots = self.icon_slots.clone();
            let dir = cache_dir.to_path_buf();
            let safe_api: String = entry
                .api_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .take(48)
                .collect();
            let stem = format!("ext_{game_id}_{safe_api}");
            let http = client.clone();
            tasks.spawn(async move {
                let _permit = slots.acquire().await.ok()?;
                for ext in ["png", "jpg", "webp"] {
                    let existing = dir.join(format!("{stem}.{ext}"));
                    if tokio::fs::metadata(&existing)
                        .await
                        .is_ok_and(|m| m.is_file() && m.len() > 0)
                    {
                        return Some((idx, existing.to_string_lossy().into_owned()));
                    }
                }
                let url = Url::parse(&raw_url).ok().filter(trusted_icon_url)?;
                let resp = tokio::time::timeout(Duration::from_secs(6), http.get(url).send())
                    .await
                    .ok()?
                    .ok()?
                    .error_for_status()
                    .ok()?;
                let bytes = read_body(resp, MAX_ICON_BYTES).await.ok()?;
                let ext = detect_image_extension(&bytes)?;
                let path = dir.join(format!("{stem}.{ext}"));
                tokio::task::spawn_blocking(move || {
                    save_artwork(&path, &bytes).ok()?;
                    Some((idx, path.to_string_lossy().into_owned()))
                })
                .await
                .ok()
                .flatten()
            });
        }

        let mut paths = vec![None; entries.len()];
        while let Some(Ok(Some((idx, saved)))) = tasks.join_next().await {
            if idx < paths.len() {
                paths[idx] = Some(saved);
            }
        }
        paths
    }
}

fn select_best_psn_match<'a>(
    target_title: &str,
    prefer_ps3: bool,
    candidates: &'a [PsntlGame],
) -> Option<&'a PsntlGame> {
    let target_norm = normalized_title(target_title);
    if target_norm.is_empty() {
        return None;
    }

    let mut exact: Vec<&PsntlGame> = candidates
        .iter()
        .filter(|c| normalized_title(&c.display_title) == target_norm)
        .collect();
    if !exact.is_empty() {
        exact.sort_by(|a, b| {
            let ps3_a = prefer_ps3 && a.is_ps3();
            let ps3_b = prefer_ps3 && b.is_ps3();
            ps3_b
                .cmp(&ps3_a)
                .then_with(|| b.players_count().cmp(&a.players_count()))
        });
        return exact.into_iter().next();
    }

    // Edition-stripped fallback only when sequel tokens (numbers & Roman numerals) match identically.
    let target_base = strip_edition_suffix(target_title);
    let target_seq = sequel_tokens(target_title);
    let mut edition_matches: Vec<&PsntlGame> = candidates
        .iter()
        .filter(|c| {
            strip_edition_suffix(&c.display_title) == target_base
                && sequel_tokens(&c.display_title) == target_seq
        })
        .collect();
    edition_matches.sort_by(|a, b| b.players_count().cmp(&a.players_count()));
    edition_matches.into_iter().next()
}

fn strip_edition_suffix(title: &str) -> String {
    let mut lower = title.to_ascii_lowercase();
    for suffix in [
        "remastered",
        "remake",
        "director's cut",
        "directors cut",
        "game of the year edition",
        "goty edition",
        "complete edition",
        "definitive edition",
        "the nathan drake collection",
    ] {
        lower = lower.replace(suffix, " ");
    }
    normalized_title(&lower)
}

fn sequel_tokens(title: &str) -> Vec<String> {
    title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .filter(|word| {
            word.bytes().all(|b| b.is_ascii_digit())
                || matches!(
                    word.as_str(),
                    "i" | "ii"
                        | "iii"
                        | "iv"
                        | "v"
                        | "vi"
                        | "vii"
                        | "viii"
                        | "ix"
                        | "x"
                        | "xi"
                        | "xii"
                        | "xiii"
                        | "xiv"
                        | "xv"
                        | "xvi"
                )
        })
        .collect()
}

fn parse_psntl_trophy_html(html: &str) -> Vec<ExternalAchievement> {
    let mut results = Vec::new();
    for block in html.split("<td class=\"trophy_image\"").skip(1) {
        let row_end = block.find("</tr>").unwrap_or(block.len());
        let row = &block[..row_end];

        let icon_url = extract_attr_after(row, "<img ", "src=\"").and_then(clean_icon_url);
        let Some((index_num, raw_title)) = extract_indexed_element(row, "id=\"trophytitle") else {
            continue;
        };
        let title = clean_inline_html(&raw_title);
        if title.is_empty() {
            continue;
        }
        let description = extract_by_id(row, &format!("trophydescription{index_num}"))
            .map(|text| clean_inline_html(&text))
            .filter(|text| !text.is_empty());

        let grade = extract_psntl_grade(row);
        let rarity = extract_psntl_rarity(row);
        let zero_based = index_num.saturating_sub(1);

        results.push(ExternalAchievement {
            api_name: format!("psn:{zero_based:03}"),
            title,
            description,
            icon_url,
            grade,
            rarity,
            source: "psn",
        });
    }
    results
}

fn extract_psntl_grade(row: &str) -> Option<String> {
    for (needle, label) in [
        ("title platinum", "Platinum"),
        ("gametitle platinum", "Platinum"),
        ("title gold", "Gold"),
        ("gametitle gold", "Gold"),
        ("title silver", "Silver"),
        ("gametitle silver", "Silver"),
        ("title bronze", "Bronze"),
        ("gametitle bronze", "Bronze"),
    ] {
        if row.contains(needle) {
            return Some(label.into());
        }
    }
    None
}

fn extract_psntl_rarity(row: &str) -> Option<String> {
    if let Some((_, sony_col)) = row.split_once("class=\"sonytrophyrare\"") {
        if let Some(title_attr) = extract_attr_after(sony_col, "class=\"sorticon\"", "title=\"")
            .or_else(|| extract_attr_after(sony_col, "<div", "title=\""))
        {
            let clean = html_escape::decode_html_entities(title_attr).into_owned();
            let normalized = clean.replace(" - ", " · ").trim().to_owned();
            if !normalized.is_empty() {
                return Some(normalized);
            }
        }
    }
    if let Some((_, pct_col)) = row.split_once("class=\"percent\"") {
        if let Some((_, after_gt)) = pct_col.split_once('>') {
            if let Some((inner, _)) = after_gt.split_once("</div>") {
                let clean = clean_inline_html(inner);
                if clean.ends_with('%') {
                    return Some(clean);
                }
            }
        }
    }
    None
}

fn match_psnprofiles_search(html: &str, target_title: &str) -> Option<String> {
    let target_norm = normalized_title(target_title);
    for segment in html.split("href=\"/trophies/").skip(1) {
        let Some((slug, after_href)) = segment.split_once('"') else {
            continue;
        };
        if !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            continue;
        }
        let Some((_, after_gt)) = after_href.split_once('>') else {
            continue;
        };
        let Some((anchor_inner, _)) = after_gt.split_once("</a>") else {
            continue;
        };
        let text = clean_inline_html(anchor_inner);
        if !text.is_empty() && normalized_title(&text) == target_norm {
            return Some(format!("/trophies/{slug}"));
        }
    }
    None
}

fn parse_psnprofiles_trophy_html(html: &str) -> Vec<ExternalAchievement> {
    let mut results = Vec::new();
    for (idx, row) in html.split("<tr").skip(1).enumerate() {
        let Some((_, title_anchor)) = row.split_once("class=\"title\"") else {
            continue;
        };
        let Some((_, after_gt)) = title_anchor.split_once('>') else {
            continue;
        };
        let Some((raw_title, after_title)) = after_gt.split_once("</a>") else {
            continue;
        };
        let title = clean_inline_html(raw_title);
        if title.is_empty() {
            continue;
        }
        let description = after_title
            .split_once("<br")
            .and_then(|(_, rest)| rest.split_once('>'))
            .and_then(|(_, rest)| rest.split_once("</td>"))
            .map(|(desc, _)| clean_inline_html(desc))
            .filter(|desc| !desc.is_empty());
        let icon_url = extract_attr_after(row, "<img", "src=\"").and_then(clean_icon_url);
        let grade = ["Platinum", "Gold", "Silver", "Bronze"]
            .into_iter()
            .find(|g| row.contains(&format!("title=\"{g}\"")))
            .map(str::to_owned);
        results.push(ExternalAchievement {
            api_name: format!("psn:{idx:03}"),
            title,
            description,
            icon_url,
            grade,
            rarity: None,
            source: "psn",
        });
    }
    results
}

fn extract_indexed_element(html: &str, prefix: &str) -> Option<(u32, String)> {
    let (_, after) = html.split_once(prefix)?;
    let (digits, rest) = after.split_once('"')?;
    let index = digits.trim().parse::<u32>().ok()?;
    let (_, after_gt) = rest.split_once('>')?;
    let end = after_gt.find("</a>").or_else(|| after_gt.find("</div>"))?;
    Some((index, after_gt[..end].to_owned()))
}

fn extract_by_id(html: &str, id: &str) -> Option<String> {
    let pattern = format!("id=\"{id}\"");
    let (_, after) = html.split_once(&pattern)?;
    let (_, after_gt) = after.split_once('>')?;
    let (inner, _) = after_gt.split_once("</div>")?;
    Some(inner.to_owned())
}

fn extract_attr_after<'a>(html: &'a str, marker: &str, attr_prefix: &str) -> Option<&'a str> {
    let (_, after_marker) = html.split_once(marker)?;
    let tag_end = after_marker.find('>')?;
    let tag = &after_marker[..tag_end];
    let (_, after_attr) = tag.split_once(attr_prefix)?;
    let (val, _) = after_attr.split_once('"')?;
    Some(val)
}

fn clean_inline_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = html_escape::decode_html_entities(&out);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_icon_url(raw: &str) -> Option<String> {
    let normalized = if let Some(rest) = raw.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        raw.trim().to_owned()
    };
    let url = Url::parse(&normalized).ok()?;
    trusted_icon_url(&url).then(|| url.into())
}

fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 160
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn form_urlencode(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(*byte));
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn trusted_trophy_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            matches!(
                host,
                "psntrophyleaders.com"
                    | "www.psntrophyleaders.com"
                    | "np.sentl.com"
                    | "psnprofiles.com"
                    | "www.psnprofiles.com"
                    | "i.psnprofiles.com"
                    | "api.rawg.io"
                    | "media.rawg.io"
            )
        })
}

fn trusted_icon_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            matches!(
                host,
                "np.sentl.com"
                    | "psntrophyleaders.com"
                    | "i.psnprofiles.com"
                    | "media.rawg.io"
                    | "media.steampowered.com"
                    | "cdn.steamcommunity.com"
                    | "steamcdn-a.akamaihd.net"
            ) || host.ends_with(".steamstatic.com")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_psn_trophy_rows_and_prevents_sequel_mismatches() {
        let html = r#"
        <table>
          <tr>
            <td class="trophy_image">
              <a href="/game/view/uncharted-drakes-fortune-ps3/1"><img src="https://np.sentl.com/images/games/7dcb4a95/s/51c24491.png" class="trophy-image standard round" alt="" /></a>
            </td>
            <td class="trophy_title">
              <span class="title platinum"></span>
              <div class="gametitle platinum"><a href="https://psntrophyleaders.com/game/view/uncharted-drakes-fortune-ps3/1" id="trophytitle1">Platinum</a></div>
              <div class="description"><div class="standard" id="trophydescription1">Platinum</div></div>
            </td>
            <td class="sonytrophyrare"><div id="sortSonyUltraRare" class="sorticon" title="Ultra Rare - 3.3%">Ultra Rare</div></td>
          </tr>
          <tr>
            <td class="trophy_image">
              <a href="/game/view/uncharted-drakes-fortune-ps3/2"><img src="https://np.sentl.com/images/games/7dcb4a95/s/126d4492.png" class="trophy-image standard round" alt="" /></a>
            </td>
            <td class="trophy_title">
              <span class="title bronze"></span>
              <div class="gametitle bronze"><a href="https://psntrophyleaders.com/game/view/uncharted-drakes-fortune-ps3/2" id="trophytitle2">First Treasure</a></div>
              <div class="description"><div class="standard" id="trophydescription2">Find one treasure</div></div>
            </td>
            <td class="sonytrophyrare"><div id="sortSonyCommon" class="sorticon" title="Common - 72%">Common</div></td>
          </tr>
        </table>"#;

        let trophies = parse_psntl_trophy_html(html);
        assert_eq!(trophies.len(), 2);
        assert_eq!(trophies[0].api_name, "psn:000");
        assert_eq!(trophies[0].grade.as_deref(), Some("Platinum"));
        assert_eq!(trophies[0].rarity.as_deref(), Some("Ultra Rare · 3.3%"));
        assert_eq!(trophies[1].api_name, "psn:001");
        assert_eq!(trophies[1].title, "First Treasure");
        assert_eq!(
            trophies[1].description.as_deref(),
            Some("Find one treasure")
        );
        assert_eq!(trophies[1].grade.as_deref(), Some("Bronze"));
        assert_eq!(
            trophies[1].icon_url.as_deref(),
            Some("https://np.sentl.com/images/games/7dcb4a95/s/126d4492.png")
        );

        let gta5 = PsntlGame {
            display_title: "Grand Theft Auto V".into(),
            sort_title: "grand-theft-auto-v-ps4".into(),
            platform: serde_json::json!("4"),
            num_played: Some("500000".into()),
        };
        let tes5 = PsntlGame {
            display_title: "The Elder Scrolls V: Skyrim".into(),
            sort_title: "the-elder-scrolls-v-skyrim-ps4".into(),
            platform: serde_json::json!("4"),
            num_played: Some("300000".into()),
        };
        assert!(select_best_psn_match("The Elder Scrolls VI", false, &[gta5, tes5]).is_none());
    }
}
