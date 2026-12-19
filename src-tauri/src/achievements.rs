pub(crate) mod larp;
pub(crate) mod non_steam;
pub(crate) mod rpcs3;

use crate::{
    commands::query,
    db::{AchievementWrite, Database, IntegrationSettings, Unlock},
    emulator::EmulatorWatcher,
    metadata::{
        exact_match, normalized_title, read_body, save_artwork, steam_id, steam_url,
        MetadataService,
    },
    overlay::Overlay,
    tracker::Tracker,
};
use non_steam::TrophyClient;
use reqwest::{redirect::Policy, Client, Url};
use serde::{de::DeserializeOwned, Deserialize};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Semaphore;

const STEAM_API: &str = "https://api.steampowered.com/ISteamUserStats";

pub(crate) struct AchievementEngine {
    cache: PathBuf,
    client: OnceLock<Client>,
    trophies: TrophyClient,
    sync_slots: Semaphore,
    pub watcher: EmulatorWatcher,
}

#[derive(Deserialize)]
struct SchemaResponse {
    game: SchemaGame,
}
#[derive(Deserialize)]
struct SchemaGame {
    #[serde(rename = "availableGameStats")]
    stats: Option<SchemaStats>,
}
#[derive(Deserialize)]
struct SchemaStats {
    achievements: Option<Vec<SteamDefinition>>,
}
#[derive(Deserialize)]
struct SteamDefinition {
    name: String,
    #[serde(rename = "displayName")]
    title: Option<String>,
    description: Option<String>,
    icon: Option<String>,
    icongray: Option<String>,
}
#[derive(Deserialize)]
struct PlayerResponse {
    playerstats: PlayerStats,
}
#[derive(Deserialize)]
struct PlayerStats {
    success: bool,
    achievements: Option<Vec<PlayerAchievement>>,
}
#[derive(Deserialize)]
struct PlayerAchievement {
    apiname: String,
    achieved: u8,
    unlocktime: Option<i64>,
}

impl AchievementEngine {
    pub fn new(cache: PathBuf, watcher: EmulatorWatcher) -> Self {
        Self {
            cache,
            watcher,
            client: OnceLock::new(),
            trophies: TrophyClient::new(),
            sync_slots: Semaphore::new(2),
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache
    }

    fn client(&self) -> Result<&Client, String> {
        if let Some(client) = self.client.get() {
            return Ok(client);
        }
        let client = Client::builder()
            .tls_backend_native()
            .https_only(true)
            // Never forward the query string containing the API key to a redirect.
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(1)
            .build()
            .map_err(|_| "Could not initialize the Steam Web API client.")?;
        Ok(self.client.get_or_init(|| client))
    }

    pub async fn sync(
        &self,
        app: &AppHandle,
        database: Database,
        metadata: &MetadataService,
        game_id: i64,
        since: Option<i64>,
        automatic: bool,
    ) -> Result<usize, String> {
        let _game = metadata.lock_game(game_id).await;
        if database.xbox_only(game_id)? {
            return if automatic {
                Ok(0)
            } else {
                Err("Xbox achievements are managed through Xbox import.".into())
            };
        }
        let observer = database.clone();
        let result=async {
        let reader = database.clone();
        let ((title, app_id, metadata_source, metadata_id, exe_path, launch_args), settings) =
            query(move || {
                Ok((
                    reader.game_achievement_context(game_id)?,
                    reader.integration_settings()?,
                ))
            })
            .await?;

        let Some(app_id) = app_id else {
            return self
                .sync_non_steam(
                    app,
                    database,
                    metadata,
                    game_id,
                    &title,
                    metadata_source.as_deref(),
                    metadata_id.as_deref(),
                    exe_path.as_deref(),
                    launch_args.as_deref(),
                    &settings,
                    since,
                )
                .await;
        };

        let Some(key) = settings.steam_api_key.as_deref() else {
            return Err("Set a Steam Web API key in Settings to use Steam sync.".into());
        };
        let app_id = steam_id(app_id)?;
        let app_id_string = app_id.to_string();
        let _slot = self
            .sync_slots
            .acquire()
            .await
            .map_err(|_| "Steam sync is unavailable.")?;
        let common = [
            ("key", key.trim()),
            ("appid", app_id_string.as_str()),
            ("l", "english"),
        ];
        let schema = self.request::<SchemaResponse>("GetSchemaForGame/v2/", &common);
        let player = async {
            let steam_id = settings.steam_id_64.trim();
            if steam_id.is_empty() {
                return Err("Enter your SteamID64 in Settings.");
            }
            let response = self
                .request::<PlayerResponse>(
                    "GetPlayerAchievements/v1/",
                    &[common[0], common[1], ("steamid", steam_id)],
                )
                .await;
            match response {
                Ok(response) if response.playerstats.success => Ok(response.playerstats.achievements.unwrap_or_default()),
                _ => Err("Steam player achievements could not be read. Check your SteamID64, API key, and Game Details privacy."),
            }
        };
        let (schema, player) = tokio::join!(schema, player);
        let mut issues = Vec::new();
        let definitions = match schema {
            Ok(response) => response
                .game
                .stats
                .and_then(|stats| stats.achievements)
                .unwrap_or_default(),
            Err(error) => {
                issues.push(error);
                Vec::new()
            }
        };
        let mut unlocked: HashMap<_, _> = match player {
            Ok(entries) => entries
                .into_iter()
                .filter(|entry| entry.achieved == 1)
                .map(|entry| (entry.apiname, entry.unlocktime.filter(|time| *time > 0)))
                .collect(),
            Err(error) => {
                // A successful empty schema has no player unlocks to retrieve.
                if !definitions.is_empty() || !issues.is_empty() {
                    issues.push(error.into());
                }
                HashMap::new()
            }
        };
        let mut writes = Vec::with_capacity(definitions.len() + unlocked.len());
        for definition in definitions {
            if !valid_api_name(&definition.name) {
                continue;
            }
            let stem = icon_stem(app_id, &definition.name);
            let gray_stem = format!("{stem}_gray");
            let (icon, gray) = tokio::join!(
                self.icon(&stem, definition.icon.as_deref()),
                self.icon(&gray_stem, definition.icongray.as_deref()),
            );
            let earned = unlocked.remove(&definition.name);
            let title = definition
                .title
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| pretty_name(&definition.name));
            writes.push(AchievementWrite {
                api_name: definition.name,
                title,
                description: definition
                    .description
                    .filter(|text| !text.trim().is_empty())
                    .map(|text| html_escape::decode_html_entities(&text).into_owned()),
                icon_path: icon,
                icon_gray_path: gray,
                source: "steam",
                grade: None,
                rarity: None,
                has_definition: true,
                unlocked: earned.is_some(),
                unlock_epoch: earned.flatten(),
            });
        }
        for (api_name, unlock_epoch) in unlocked {
            if !valid_api_name(&api_name) {
                continue;
            }
            let mut entry = unlocked_entry(api_name, "steam");
            entry.unlock_epoch = unlock_epoch;
            writes.push(entry);
        }
        let count = writes.len();
        if count > 0 || issues.is_empty() {
            let unlocks =
                query(move || database.write_achievements(game_id, app_id, &writes, since)).await?;
            publish(app, Some(game_id), unlocks, since.is_some());
            let _ = app.emit("game-metadata-updated", game_id);
        }
        if issues.is_empty() {
            Ok(count)
        } else {
            Err(issues.join(" "))
        }
        }.await;
        observer.record_sync(game_id, result.as_ref().err().map(String::as_str))?;
        let _ = app.emit("game-metadata-updated", game_id);
        if automatic
            && matches!(&result,Err(error) if error=="Set a Steam Web API key in Settings to use Steam sync.")
        {
            return Ok(0);
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_non_steam(
        &self,
        app: &AppHandle,
        database: Database,
        metadata: &MetadataService,
        game_id: i64,
        title: &str,
        metadata_source: Option<&str>,
        metadata_id: Option<&str>,
        exe_path: Option<&str>,
        launch_args: Option<&str>,
        settings: &IntegrationSettings,
        since: Option<i64>,
    ) -> Result<usize, String> {
        let _slot = self
            .sync_slots
            .acquire()
            .await
            .map_err(|_| "Achievement sync is unavailable.")?;

        let prefer_ps3 = rpcs3::is_rpcs3_configured(exe_path, launch_args);
        let is_larp_xbox = !prefer_ps3 && larp::is_larp_or_xbox_build(exe_path, launch_args);
        let larp_title_id = if is_larp_xbox {
            larp::extract_title_id(exe_path, launch_args)
        } else {
            None
        };
        let scan_title = title.to_owned();
        let scan_exe = exe_path.map(str::to_owned);
        let scan_args = launch_args.map(str::to_owned);
        let scan_paths = settings.custom_emulator_paths.clone();
        let scan_cache = self.cache.clone();
        let larp_exe = exe_path.map(str::to_owned);
        let larp_args = launch_args.map(str::to_owned);
        let larp_paths = settings.custom_emulator_paths.clone();

        if is_larp_xbox {
            let cleaner = database.clone();
            let _ = query(move || cleaner.clear_source_achievements(game_id, "psn")).await;
        }

        let (local_rpcs3, local_larp, external_res) = tokio::join!(
            query(move || Ok(rpcs3::scan_game_trophies(
                &scan_title,
                scan_exe.as_deref(),
                scan_args.as_deref(),
                &scan_paths,
                &scan_cache,
            ))),
            query(move || Ok(larp::scan_game_achievements(
                larp_exe.as_deref(),
                larp_args.as_deref(),
                &larp_paths,
            ))),
            self.trophies.fetch_for_game(
                title,
                prefer_ps3,
                metadata_source,
                metadata_id,
                settings.rawg_api_key.as_deref(),
            ),
        );

        let unavailable = local_rpcs3.is_err() || external_res.is_err();
        let rpcs3_trophies = local_rpcs3.unwrap_or_default();
        let larp_achievements = local_larp.unwrap_or_default();
        let larp_title_id = larp_title_id
            .or_else(|| larp_achievements.first().map(|item| item.title_id.clone()));
        let mut external = external_res.unwrap_or_default();

        // Optional fallback for PC/GOG/Wiki games when the user has a Steam API key configured.
        if external.is_empty() && rpcs3_trophies.is_empty() && larp_achievements.is_empty() {
            if let Some(steam_key) = settings.steam_api_key.as_deref() {
                if let Ok(candidates) = metadata.search(title).await {
                    if let Some(matched_app_id) = exact_match(title, &candidates) {
                        let app_str = matched_app_id.to_string();
                        if let Ok(schema) = self
                            .request::<SchemaResponse>(
                                "GetSchemaForGame/v2/",
                                &[
                                    ("key", steam_key.trim()),
                                    ("appid", app_str.as_str()),
                                    ("l", "english"),
                                ],
                            )
                            .await
                        {
                            for def in schema
                                .game
                                .stats
                                .and_then(|s| s.achievements)
                                .unwrap_or_default()
                            {
                                if !valid_api_name(&def.name) {
                                    continue;
                                }
                                external.push(non_steam::ExternalAchievement {
                                    api_name: format!("community:{}", def.name),
                                    title: def
                                        .title
                                        .filter(|t| !t.trim().is_empty())
                                        .unwrap_or_else(|| pretty_name(&def.name)),
                                    description: def.description.filter(|d| !d.trim().is_empty()),
                                    icon_url: def.icon,
                                    grade: None,
                                    rarity: None,
                                    source: "community",
                                });
                            }
                        }
                    }
                }
            }
        }

        let cached_icons = self
            .trophies
            .cache_icons(&self.cache, game_id, &external)
            .await;

        let mut writes = Vec::new();
        let mut larp_by_id: HashMap<u32, larp::LarpAchievement> = larp_achievements
            .into_iter()
            .map(|item| (item.id, item))
            .collect();
        if !external.is_empty() {
            let mut rpcs3_by_api: HashMap<String, &rpcs3::Rpcs3Trophy> = rpcs3_trophies
                .iter()
                .map(|t| (format!("psn:{:03}", t.id), t))
                .collect();
            let rpcs3_by_title: HashMap<String, &rpcs3::Rpcs3Trophy> = rpcs3_trophies
                .iter()
                .map(|t| (normalized_title(&t.title), t))
                .collect();

            let mut xbox_index: u32 = 0;
            for (idx, ext) in external.into_iter().enumerate() {
                if is_larp_xbox
                    && ext
                        .grade
                        .as_deref()
                        .is_some_and(|g| g.eq_ignore_ascii_case("platinum"))
                {
                    // Xbox games do not have a PlayStation Platinum trophy; skip it so 1-based IDs align.
                    continue;
                }
                if is_larp_xbox {
                    xbox_index += 1;
                }
                let matched_larp = if is_larp_xbox {
                    larp_by_id.remove(&xbox_index)
                } else {
                    None
                };
                let matched_rpcs3 = rpcs3_by_api
                    .remove(&ext.api_name)
                    .or_else(|| rpcs3_by_title.get(&normalized_title(&ext.title)).copied());
                let local_unlocked = matched_larp.as_ref().is_some_and(|l| l.unlocked)
                    || matched_rpcs3.is_some_and(|r| r.unlocked);
                let local_epoch = matched_larp
                    .as_ref()
                    .and_then(|l| l.unlock_epoch)
                    .or_else(|| matched_rpcs3.and_then(|r| r.unlock_epoch));
                let icon_path = cached_icons.get(idx).cloned().flatten().or_else(|| {
                    matched_rpcs3
                        .and_then(|r| r.icon_file.as_ref())
                        .map(|p| p.to_string_lossy().into_owned())
                });
                let grade = if is_larp_xbox {
                    None
                } else {
                    ext.grade
                        .or_else(|| matched_rpcs3.and_then(|r| r.grade.clone()))
                };
                let api_name = if let Some(ref tid) = larp_title_id {
                    format!("larp:{tid}:{xbox_index}")
                } else {
                    ext.api_name
                };
                let source = if local_unlocked {
                    "local_emu"
                } else if is_larp_xbox {
                    "community"
                } else {
                    ext.source
                };

                writes.push(AchievementWrite {
                    api_name,
                    title: ext.title,
                    description: ext.description,
                    icon_path,
                    icon_gray_path: None,
                    source,
                    grade,
                    rarity: ext.rarity,
                    has_definition: true,
                    unlocked: local_unlocked,
                    unlock_epoch: local_epoch,
                });
            }

            // Include any DLC or extra RPCS3 trophies not present in the base web list.
            for (_, extra) in rpcs3_by_api {
                if writes
                    .iter()
                    .any(|w| normalized_title(&w.title) == normalized_title(&extra.title))
                {
                    continue;
                }
                writes.push(AchievementWrite {
                    api_name: format!("psn:{:03}", extra.id),
                    title: extra.title.clone(),
                    description: extra.description.clone(),
                    icon_path: extra
                        .icon_file
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                    icon_gray_path: None,
                    source: if extra.unlocked { "local_emu" } else { "psn" },
                    grade: extra.grade.clone(),
                    rarity: None,
                    has_definition: true,
                    unlocked: extra.unlocked,
                    unlock_epoch: extra.unlock_epoch,
                });
            }
        } else {
            for item in rpcs3_trophies {
                writes.push(AchievementWrite {
                    api_name: format!("psn:{:03}", item.id),
                    title: item.title,
                    description: item.description,
                    icon_path: item.icon_file.map(|p| p.to_string_lossy().into_owned()),
                    icon_gray_path: None,
                    source: if item.unlocked { "local_emu" } else { "psn" },
                    grade: item.grade,
                    rarity: None,
                    has_definition: true,
                    unlocked: item.unlocked,
                    unlock_epoch: item.unlock_epoch,
                });
            }
        }

        for (_, item) in larp_by_id {
            writes.push(AchievementWrite {
                api_name: format!("larp:{}:{}", item.title_id, item.id),
                title: format!("Achievement #{}", item.id),
                description: Some(if item.unlocked {
                    "Unlocked in LarpCity (100%).".into()
                } else {
                    format!("LarpCity progress: {}%.", item.percent)
                }),
                icon_path: None,
                icon_gray_path: None,
                source: "local_emu",
                grade: None,
                rarity: None,
                has_definition: false,
                unlocked: item.unlocked,
                unlock_epoch: item.unlock_epoch,
            });
        }

        let count = writes.len();
        if count == 0 && unavailable {
            return Err("Could not check achievement providers. Try syncing again.".into());
        }
        let unlocks =
            query(move || database.write_non_steam_achievements(game_id, &writes, since)).await?;
        publish(app, Some(game_id), unlocks, since.is_some());
        let _ = app.emit("game-metadata-updated", game_id);
        let _ = app.emit("library-stats-changed", ());
        Ok(count)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        query: &[(&str, &str)],
    ) -> Result<T, String> {
        let response = self
            .client()?
            .get(format!("{STEAM_API}/{endpoint}"))
            .query(query)
            .send()
            .await
            .map_err(|_| "Could not connect to the Steam Web API.")?;
        if !response.status().is_success() {
            return Err(format!(
                "The Steam Web API returned HTTP {}.",
                response.status().as_u16()
            ));
        }
        let bytes = read_body(response, 4 * 1024 * 1024)
            .await
            .map_err(|_| "Could not read the Steam Web API response.")?;
        serde_json::from_slice(&bytes)
            .map_err(|_| "Steam returned an invalid achievement response.".into())
    }

    async fn icon(&self, stem: &str, value: Option<&str>) -> Option<String> {
        let path = self.cache.join(format!("{stem}.jpg"));
        if tokio::fs::metadata(&path)
            .await
            .is_ok_and(|info| info.is_file() && info.len() > 0)
        {
            return Some(path.to_string_lossy().into_owned());
        }
        let mut url = Url::parse(value?).ok()?;
        if url.scheme() == "http" {
            url.set_scheme("https").ok()?;
        }
        if !steam_url(&url) && !icon_media_host(&url) {
            return None;
        }
        let response = self
            .client()
            .ok()?
            .get(url)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let bytes = read_body(response, 1024 * 1024).await.ok()?;
        if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) && !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        tokio::task::spawn_blocking(move || {
            save_artwork(&path, &bytes).ok()?;
            Some(path.to_string_lossy().into_owned())
        })
        .await
        .ok()
        .flatten()
    }
}

fn icon_media_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| matches!(host, "media.steampowered.com" | "cdn.steamcommunity.com"))
}

fn icon_stem(app_id: u32, name: &str) -> String {
    if name.len() <= 150
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        format!("{app_id}_{name}")
    } else {
        let mut hash = DefaultHasher::new();
        name.hash(&mut hash);
        format!("{app_id}_{:016x}", hash.finish())
    }
}

pub(crate) fn valid_api_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 256
        && !name.starts_with("gamevault:")
        && !name.chars().any(char::is_control)
}

fn pretty_name(name: &str) -> String {
    let title = name.strip_prefix("ACH_").unwrap_or(name).replace('_', " ");
    if title.trim().is_empty() {
        name.into()
    } else {
        title
    }
}

pub(crate) fn unlocked_entry(api_name: String, source: &'static str) -> AchievementWrite {
    AchievementWrite {
        title: pretty_name(&api_name),
        api_name,
        description: None,
        icon_path: None,
        icon_gray_path: None,
        source,
        grade: None,
        rarity: None,
        has_definition: false,
        unlocked: true,
        unlock_epoch: None,
    }
}

pub(crate) fn playing_since(app: &AppHandle, game_id: Option<i64>) -> Option<i64> {
    let status = app.try_state::<Tracker>()?.status().ok()??;
    (!status.is_paused && game_id.is_none_or(|id| id == status.game_id))
        .then_some(status.started_epoch)
}

pub(crate) fn publish(app: &AppHandle, game_id: Option<i64>, unlocks: Vec<Unlock>, toast: bool) {
    let _ = app.emit("achievements-changed", game_id);
    if toast {
        let overlay = app.state::<Arc<Overlay>>();
        for unlock in unlocks {
            overlay.enqueue(unlock);
        }
    }
}

pub(crate) fn sync_after_exit(app: AppHandle, database: Database, game_id: i64, started: i64) {
    tauri::async_runtime::spawn(async move {
        let engine = app.state::<Arc<AchievementEngine>>();
        let metadata = app.state::<Arc<MetadataService>>();
        if let Err(error) = engine
            .sync(&app, database, &metadata, game_id, Some(started), true)
            .await
        {
            eprintln!("GameVault achievement sync: {error}");
        }
    });
}

pub(crate) fn settings_paths_valid(paths: &[String]) -> bool {
    paths
        .iter()
        .all(|path| !path.contains('\0') && Path::new(path).is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_steam_schema_and_player_response_fields() {
        let schema: SchemaResponse = serde_json::from_str(r#"{
          "game":{"availableGameStats":{"achievements":[
            {"name":"ACH_TEST","displayName":"Test","description":"Example","icon":"color","icongray":"locked"}]}}
        }"#).unwrap();
        let definitions = schema.game.stats.unwrap().achievements.unwrap();
        assert_eq!(definitions[0].title.as_deref(), Some("Test"));
        assert_eq!(definitions[0].icongray.as_deref(), Some("locked"));
        let stats: PlayerResponse = serde_json::from_str(r#"{
          "playerstats":{"success":true,"achievements":[{"apiname":"ACH_TEST","achieved":1,"unlocktime":1700000000}]}
        }"#).unwrap();
        assert!(stats.playerstats.success);
        assert_eq!(
            stats.playerstats.achievements.unwrap()[0].unlocktime,
            Some(1_700_000_000)
        );
        assert_eq!(icon_stem(620, "ACH_TEST"), "620_ACH_TEST");
        assert!(!icon_stem(620, "../test").contains('/'));
    }
}
