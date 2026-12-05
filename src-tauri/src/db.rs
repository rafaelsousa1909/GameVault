use crate::metadata::{CatalogCandidate, GameMetadata};
mod achievements;
pub(crate) mod archive;
mod backlog;
mod collection;
mod preferences;
mod stats;
mod xbox;
pub(crate) use achievements::{Achievement, AchievementWrite, IntegrationSettings, Unlock};
pub(crate) use preferences::ThemeSettings;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
pub(crate) use stats::LibraryStats;
use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

#[derive(Clone)]
pub(crate) struct Database {
    connection: Arc<Mutex<Connection>>,
    catalog_revision: Arc<AtomicU64>,
}

#[derive(Serialize)]
pub(crate) struct Game {
    unlocked_achievements: i64,
    total_achievements: i64,
    id: i64,
    title: String,
    exe_name: String,
    exe_path: Option<String>,
    cover_path: Option<String>,
    banner_path: Option<String>,
    status: String,
    total_seconds: i64,
    last_played: Option<String>,
    created_at: String,
    steam_app_id: Option<i64>,
    metadata_source: Option<String>,
    achievements_checked: bool,
    next_rank: Option<i64>,
    steam_prior: Option<i64>,
    sync_at: Option<String>,
    xbox_linked: bool,
    sync_issue: Option<String>,
    rom_path: Option<String>,
    description: Option<String>,
    genres: Vec<String>,
    developer: Option<String>,
    release_date: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct GameSession {
    id: i64,
    game_id: i64,
    started_at: String,
    ended_at: Option<String>,
    duration_seconds: i64,
}

pub(crate) struct TrackedGame {
    pub id: i64,
    pub title: String,
    pub exe_name: String,
    pub exe_path: String,
    pub is_rom: bool,
}

impl Database {
    pub fn open() -> Result<(Self, PathBuf, PathBuf), Box<dyn std::error::Error>> {
        let local_data = env::var_os("LOCALAPPDATA")
            .filter(|path| !path.is_empty())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is missing"))?;
        let directory = PathBuf::from(local_data).join("GameVault");
        let artwork = directory.join("cache").join("artwork");
        let achievements = directory.join("cache").join("achievements");
        fs::create_dir_all(&artwork)?;
        fs::create_dir_all(&achievements)?;
        Ok((
            Self::open_file(&directory.join("vault.db"))?,
            artwork,
            achievements,
        ))
    }

    fn open_file(path: &Path) -> rusqlite::Result<Self> {
        let mut connection = Connection::open(path)?;
        connection.execute_batch(include_str!("schema.sql"))?;
        migrate_games(&mut connection)?;
        backlog::migrate(&mut connection)?;
        achievements::migrate(&mut connection)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            catalog_revision: Arc::new(AtomicU64::new(0)),
        })
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.connection
            .lock()
            .map_err(|_| "The GameVault database lock was poisoned.".into())
    }

    pub fn add_game(
        &self,
        title: &str,
        path: &str,
        status: &str,
        steam_app_id: Option<u32>,
    ) -> Result<i64, String> {
        if let Some(app_id) = steam_app_id {
            let name = executable_name(path)?;
            let conn = self.connection()?;
            let linked = conn.query_row("UPDATE games SET exe_name=?1,exe_path=?2,status=CASE WHEN status='Backlog' THEN 'Playing' ELSE status END, next_rank=NULL
                WHERE id=(SELECT id FROM games WHERE steam_app_id=?3 AND exe_path IS NULL ORDER BY id LIMIT 1)
                RETURNING id",params![name,path,app_id], |r| r.get(0)).optional().map_err(|e|e.to_string())?;
            if let Some(id) = linked {
                self.catalog_revision.fetch_add(1, Ordering::Release);
                return Ok(id);
            }
        }
        self.insert_game(title, Some(path), status, steam_app_id)
    }

    pub fn add_backlog_game(&self, title: &str, steam_app_id: u32) -> Result<i64, String> {
        self.insert_game(title, None, "Backlog", Some(steam_app_id))
    }

    pub fn can_insert_backlog_game(
        &self,
        title: &str,
        steam_app_id: Option<u32>,
    ) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("Enter a game title.".into());
        }
        let connection = self.connection()?;
        let exists = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games
                 WHERE (?1 IS NOT NULL AND steam_app_id = ?1)
                    OR (?1 IS NULL AND exe_path IS NULL AND steam_app_id IS NULL AND title = ?2 COLLATE NOCASE))",
                params![steam_app_id, title],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|error| error.to_string())?;
        if exists {
            return Err("This game is already in your library.".into());
        }
        Ok(())
    }

    pub fn add_catalog_backlog_entry(&self, candidate: &CatalogCandidate) -> Result<i64, String> {
        let title = candidate.title.trim();
        if title.is_empty() {
            return Err("Enter a game title.".into());
        }
        self.can_insert_backlog_game(title, candidate.steam_app_id)?;
        let genres = (!candidate.genres.is_empty())
            .then(|| serde_json::to_string(&candidate.genres))
            .transpose()
            .map_err(|error| error.to_string())?;
        let release_date = candidate
            .release_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| candidate.release_year.map(|year| year.to_string()));
        let connection = self.connection()?;
        connection
            .execute(
                "INSERT INTO games (
                    title, exe_name, exe_path, status, steam_app_id,
                    metadata_source, metadata_id, description, genres, developer, release_date,
                    cover_url, banner_url, created_at
                 ) VALUES (?1, '', NULL, 'Backlog', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![
                    title,
                    candidate.steam_app_id,
                    candidate.source.as_str(),
                    candidate.source_id,
                    candidate.description,
                    genres,
                    candidate.developer,
                    release_date,
                    candidate.cover_url,
                    candidate.banner_url,
                ],
            )
            .map_err(|error| error.to_string())?;
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(connection.last_insert_rowid())
    }

    pub fn add_manual_backlog_entry(
        &self,
        title: &str,
        cover_path: Option<&str>,
        cover_url: Option<&str>,
    ) -> Result<i64, String> {
        let title = title.trim();
        self.can_insert_backlog_game(title, None)?;
        let connection = self.connection()?;
        connection
            .execute(
                "INSERT INTO games (title, exe_name, exe_path, cover_path, cover_url, status, metadata_source, created_at)
                 VALUES (?1, '', NULL, ?2, ?3, 'Backlog', 'Manual', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![title, cover_path, cover_url],
            )
            .map_err(|error| error.to_string())?;
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(connection.last_insert_rowid())
    }

    fn insert_game(
        &self,
        title: &str,
        path: Option<&str>,
        status: &str,
        steam_app_id: Option<u32>,
    ) -> Result<i64, String> {
        let connection = self.connection()?;
        let title = title.trim();
        let status = status.trim();
        if title.is_empty() || status.is_empty() {
            return Err("Enter a title and status.".into());
        }
        let name = path.map(executable_name).transpose()?.unwrap_or_default();
        let already_exists = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games
                 WHERE (launch_args IS NULL AND replace(exe_path, '/', char(92)) = replace(?1, '/', char(92)) COLLATE NOCASE)
                    OR (?2 IS NOT NULL AND steam_app_id = ?2)
                    OR (?1 IS NULL AND ?2 IS NULL AND exe_path IS NULL AND steam_app_id IS NULL AND title = ?3 COLLATE NOCASE))",
                params![path, steam_app_id, title],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|error| error.to_string())?;
        if already_exists {
            return Err("This game is already in your library.".into());
        }
        let source = steam_app_id.map(|_| "Steam");
        let source_id = steam_app_id.map(|id| id.to_string());
        connection
            .execute(
                "INSERT INTO games (title, exe_name, exe_path, status, steam_app_id, metadata_source, metadata_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![title, name, path, status, steam_app_id, source, source_id],
            )
            .map_err(|error| {
                if error.sqlite_error().is_some_and(|code| {
                    code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                }) {
                    "This executable is already in your library.".into()
                } else {
                    error.to_string()
                }
            })?;
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(connection.last_insert_rowid())
    }

    pub fn edit_game(
        &self,
        game_id: i64,
        title: &str,
        path: &str,
        total_seconds: Option<i64>,
    ) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("Enter a game title.".into());
        }
        if total_seconds.is_some_and(|seconds| !(0..=9_007_199_254_740_991).contains(&seconds)) {
            return Err("Enter a valid nonnegative playtime.".into());
        }
        self.update_game(game_id, Some(title), path, total_seconds, false)
    }

    pub fn link_game_executable(&self, game_id: i64, path: &str) -> Result<(), String> {
        executable_name(path)?;
        self.update_game(game_id, None, path, None, true)
    }

    fn update_game(
        &self,
        game_id: i64,
        title: Option<&str>,
        path: &str,
        total_seconds: Option<i64>,
        require_unlinked: bool,
    ) -> Result<(), String> {
        let path = (!path.is_empty()).then_some(path);
        let name = path.map(executable_name).transpose()?;
        let connection = self.connection()?;
        let duplicate = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games WHERE id <> ?1 AND launch_args IS NULL
             AND (SELECT launch_args FROM games WHERE id = ?1) IS NULL
             AND replace(exe_path, '/', char(92)) = replace(?2, '/', char(92)) COLLATE NOCASE)",
                params![game_id, path],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|error| error.to_string())?;
        if duplicate {
            return Err("This executable is already in your library.".into());
        }
        let changed = connection
            .execute(
                "UPDATE games SET title = COALESCE(?2, title),
                     exe_name = COALESCE(?3, exe_name), exe_path = COALESCE(?4, exe_path),
                     status = CASE WHEN ?4 IS NOT NULL AND COALESCE(exe_path, '') = ''
                         AND status = 'Backlog' THEN 'Playing' ELSE status END,
                     total_seconds = COALESCE(?5, total_seconds), next_rank=CASE WHEN ?4 IS NOT NULL AND COALESCE(exe_path,'')='' THEN NULL ELSE next_rank END
                 WHERE id = ?1 AND (?5 IS NULL OR ?5 >= COALESCE(steam_prior,0)) AND (NOT ?6 OR COALESCE(exe_path,'')='')",
                params![game_id, title, name, path, total_seconds, require_unlinked],
            )
            .map_err(|error| error.to_string())?;
        if changed == 0 {
            return Err(
                "This game is no longer in your library or already has an executable.".into(),
            );
        }
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn games(&self) -> Result<Vec<Game>, String> {
        let connection = self.connection()?;
        let mut query = connection
            .prepare_cached(
                "SELECT id, title, exe_name, exe_path, cover_path, banner_path,
                        COALESCE(status, 'Playing'), COALESCE(total_seconds, 0), last_played,
                        created_at, steam_app_id, description, genres, developer, release_date,
                        (SELECT COUNT(*) FROM achievements WHERE game_id = games.id AND unlocked = 1),
                        (SELECT COUNT(*) FROM achievements WHERE game_id = games.id),
                        COALESCE(metadata_source, CASE WHEN steam_app_id IS NOT NULL THEN 'Steam' END),
                        COALESCE(achievements_checked, 0) <> 0,
                        CASE WHEN json_valid(launch_args) THEN json_extract(launch_args,'$[#-1]') END, next_rank,steam_prior,sync_at,sync_issue,
                        EXISTS(SELECT 1 FROM xbox_titles WHERE game_id=games.id)
                 FROM games ORDER BY last_played DESC, created_at DESC, id DESC",
            )
            .map_err(|error| error.to_string())?;
        let games = query
            .query_map([], |row| {
                Ok(Game {
                    unlocked_achievements: row.get(15)?,
                    total_achievements: row.get(16)?,
                    id: row.get(0)?,
                    title: row.get(1)?,
                    exe_name: row.get(2)?,
                    exe_path: row.get(3)?,
                    cover_path: row.get(4)?,
                    banner_path: row.get(5)?,
                    status: row.get(6)?,
                    total_seconds: row.get(7)?,
                    last_played: row.get(8)?,
                    created_at: row.get(9)?,
                    steam_app_id: row.get(10)?,
                    metadata_source: row.get(17)?,
                    achievements_checked: row.get(18)?,
                    rom_path: row.get(19)?,
                    next_rank: row.get(20)?,
                    steam_prior: row.get(21)?,
                    sync_at: row.get(22)?,
                    sync_issue: row.get(23)?,
                    xbox_linked: row.get(24)?,
                    description: row.get(11)?,
                    genres: row
                        .get::<_, Option<String>>(12)?
                        .and_then(|value| serde_json::from_str(&value).ok())
                        .unwrap_or_default(),
                    developer: row.get(13)?,
                    release_date: row.get(14)?,
                })
            })
            .map_err(|error| error.to_string())?;
        games
            .collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn game_sessions(&self, game_id: i64) -> Result<Vec<GameSession>, String> {
        let connection = self.connection()?;
        let mut query = connection
            .prepare_cached(
                "SELECT id, game_id, started_at, ended_at, duration_seconds
                 FROM sessions WHERE game_id = ?1 ORDER BY started_at DESC, id DESC",
            )
            .map_err(|error| error.to_string())?;
        let sessions = query
            .query_map([game_id], |row| {
                Ok(GameSession {
                    id: row.get(0)?,
                    game_id: row.get(1)?,
                    started_at: row.get(2)?,
                    ended_at: row.get(3)?,
                    duration_seconds: row.get(4)?,
                })
            })
            .map_err(|error| error.to_string())?;
        sessions
            .collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn steam_associations(&self) -> Result<Vec<(Option<i64>, String)>, String> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare_cached("SELECT steam_app_id, CASE WHEN launch_args IS NULL THEN COALESCE(exe_path, '') ELSE '' END FROM games")
            .map_err(|error| error.to_string())?;
        let associations = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|error| error.to_string())?;
        associations
            .collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn launch_configuration(
        &self,
        game_id: i64,
    ) -> Result<(Option<String>, Option<String>), String> {
        self.connection()?
            .query_row(
                "SELECT exe_path, launch_args FROM games WHERE id = ?1",
                [game_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "This game is no longer in your library.".into())
    }

    pub fn add_rom(&self, title: &str, path: &str, args: &[String]) -> Result<Option<i64>, String> {
        let name = executable_name(path)?;
        let args = serde_json::to_string(args).map_err(|error| error.to_string())?;
        let connection = self.connection()?;
        let inserted = connection
            .execute(
                "INSERT INTO games (title, exe_name, exe_path, status, launch_args, created_at)
             VALUES (?1, ?2, ?3, 'Backlog', ?4, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ON CONFLICT DO NOTHING",
                params![title, name, path, args],
            )
            .map_err(|error| error.to_string())?;
        if inserted == 0 {
            return Ok(None);
        }
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(Some(connection.last_insert_rowid()))
    }

    pub fn game_app_id(&self, game_id: i64) -> Result<Option<i64>, String> {
        self.connection()?
            .query_row(
                "SELECT steam_app_id FROM games WHERE id = ?1",
                [game_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "This game is no longer in your library.".into())
    }

    pub fn matches_metadata_target(
        &self,
        game_id: i64,
        expected_app_id: Option<i64>,
        original_title: &str,
    ) -> Result<bool, String> {
        self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM games WHERE id = ?1 AND steam_app_id IS ?2 AND title = ?3)",
            params![game_id, expected_app_id, original_title.trim()],
            |row| row.get(0),
        ).map_err(|error| error.to_string())
    }

    pub fn game_achievement_context(
        &self,
        game_id: i64,
    ) -> Result<
        (
            String,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
        String,
    > {
        self.connection()?
            .query_row(
                "SELECT title, steam_app_id, metadata_source, metadata_id, exe_path, launch_args
                 FROM games WHERE id = ?1",
                [game_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "This game is no longer in your library.".into())
    }

    pub fn game_refresh_target(
        &self,
        game_id: i64,
    ) -> Result<(String, Option<i64>, Option<String>, Option<String>), String> {
        self.connection()?
            .query_row(
                "SELECT title, steam_app_id, metadata_source, metadata_id FROM games WHERE id = ?1",
                [game_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "This game is no longer in your library.".into())
    }

    pub fn discord_game_artwork(
        &self,
        game_id: i64,
    ) -> Result<(Option<String>, Option<String>, Option<i64>), String> {
        self.connection()?
            .query_row(
                "SELECT cover_url, banner_url, steam_app_id FROM games WHERE id = ?1",
                [game_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "This game is no longer in your library.".into())
    }

    pub fn save_metadata(
        &self,
        game_id: i64,
        metadata: &GameMetadata,
        expected_app_id: Option<i64>,
    ) -> Result<bool, String> {
        let genres = (!metadata.genres.is_empty())
            .then(|| serde_json::to_string(&metadata.genres))
            .transpose()
            .map_err(|error| error.to_string())?;
        let connection = self.connection()?;
        let changed = connection
            .execute(
                "UPDATE games
                 SET steam_app_id = ?2,
                     metadata_source = COALESCE(?11, metadata_source),
                     metadata_id = COALESCE(?12, metadata_id),
                     title = CASE WHEN ?2 IS NOT NULL AND steam_app_id IS ?2 THEN title ELSE ?3 END,
                     description = ?4, genres = ?5,
                     developer = ?6, release_date = ?7, cover_path = ?8, banner_path = ?9,
                     cover_url = COALESCE(?13, cover_url), banner_url = COALESCE(?14, banner_url)
                 WHERE id = ?1 AND steam_app_id IS ?10",
                params![
                    game_id,
                    metadata.steam_app_id,
                    metadata.title,
                    metadata.description,
                    genres,
                    metadata.developer,
                    metadata.release_date,
                    metadata.cover_path,
                    metadata.banner_path,
                    expected_app_id,
                    metadata.metadata_source,
                    metadata.metadata_id,
                    metadata.cover_url,
                    metadata.banner_url,
                ],
            )
            .map_err(|error| error.to_string())?;
        if changed != 0 {
            self.catalog_revision.fetch_add(1, Ordering::Release);
        }
        Ok(changed != 0)
    }

    pub fn apply_metadata(
        &self,
        game_id: i64,
        metadata: &GameMetadata,
        preserve_title: bool,
    ) -> Result<bool, String> {
        let genres = (!metadata.genres.is_empty())
            .then(|| serde_json::to_string(&metadata.genres))
            .transpose()
            .map_err(|error| error.to_string())?;
        let connection = self.connection()?;
        if !preserve_title {
            let _ = connection.execute(
                "DELETE FROM achievements
                 WHERE game_id = ?1 AND source IN ('steam', 'psn', 'community') AND unlocked = 0",
                [game_id],
            );
        }
        let changed = connection
            .execute(
                "UPDATE games
                 SET steam_app_id = ?2,
                     metadata_source = ?3,
                     metadata_id = ?4,
                     title = CASE WHEN ?5 THEN title ELSE ?6 END,
                     description = ?7,
                     genres = ?8,
                     developer = ?9,
                     release_date = ?10,
                     cover_path = CASE WHEN ?5 THEN COALESCE(?11, cover_path) ELSE ?11 END,
                     banner_path = CASE WHEN ?5 THEN COALESCE(?12, banner_path) ELSE ?12 END,
                     cover_url = CASE WHEN ?5 THEN COALESCE(?13, cover_url) ELSE ?13 END,
                     banner_url = CASE WHEN ?5 THEN COALESCE(?14, banner_url) ELSE ?14 END,
                     achievements_checked = CASE WHEN ?5 THEN achievements_checked ELSE 0 END
                 WHERE id = ?1",
                params![
                    game_id,
                    metadata.steam_app_id,
                    metadata.metadata_source,
                    metadata.metadata_id,
                    preserve_title,
                    metadata.title,
                    metadata.description,
                    genres,
                    metadata.developer,
                    metadata.release_date,
                    metadata.cover_path,
                    metadata.banner_path,
                    metadata.cover_url,
                    metadata.banner_url,
                ],
            )
            .map_err(|error| error.to_string())?;
        if changed != 0 {
            self.catalog_revision.fetch_add(1, Ordering::Release);
        }
        Ok(changed != 0)
    }

    pub fn apply_manual_metadata(
        &self,
        game_id: i64,
        title: &str,
        cover_path: Option<&str>,
        cover_url: Option<&str>,
    ) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("Enter a game title.".into());
        }
        let connection = self.connection()?;
        let changed = connection
            .execute(
                "UPDATE games
                 SET title = ?2,
                     cover_path = COALESCE(?3, cover_path),
                     banner_path = CASE WHEN ?3 IS NOT NULL THEN ?3 ELSE banner_path END,
                     cover_url = CASE WHEN ?3 IS NOT NULL THEN ?4 ELSE cover_url END,
                     banner_url = CASE WHEN ?3 IS NOT NULL THEN ?4 ELSE banner_url END,
                     metadata_source = 'Manual'
                 WHERE id = ?1",
                params![game_id, title, cover_path, cover_url],
            )
            .map_err(|error| error.to_string())?;
        if changed == 0 {
            return Err("This game is no longer in your library.".into());
        }
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn update_game_status(&self, game_id: i64, status: &str) -> Result<(), String> {
        if !matches!(status, "Playing" | "Completed" | "Backlog" | "Dropped") {
            return Err("Select a valid game status.".into());
        }
        let changed = self
            .connection()?
            .execute(
                "UPDATE games SET status = ?2, next_rank=CASE WHEN ?2='Backlog' THEN next_rank END WHERE id = ?1",
                params![game_id, status],
            )
            .map_err(|error| error.to_string())?;
        if changed == 0 {
            return Err("This game is no longer in your library.".into());
        }
        Ok(())
    }

    pub fn change_session(
        &self,
        game: i64,
        session: i64,
        seconds: Option<i64>,
    ) -> Result<(), String> {
        if seconds.is_some_and(|s| !(0..=9_007_199_254_740_991).contains(&s)) {
            return Err("Enter a valid nonnegative playtime.".into());
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(|e| e.to_string())?;
        let previous: i64 = tx.query_row("SELECT duration_seconds FROM sessions WHERE id=?1 AND game_id=?2 AND ended_at IS NOT NULL",
            params![session,game], |r| r.get(0)).map_err(|_| "Select a finished session.".to_string())?;
        let delta = seconds.unwrap_or(0) - previous;
        if let Some(duration) = seconds {
            // Keep the earliest recorded activity when shortening a session.
            tx.execute("WITH totals AS MATERIALIZED (SELECT day, SUM(seconds) OVER (ORDER BY day ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS elapsed,
                    MAX(day) OVER () AS last FROM session_days WHERE session_id=?1)
                UPDATE session_days SET seconds=CASE WHEN day=(SELECT last FROM totals LIMIT 1) AND ?3>0 THEN seconds+?3
                    ELSE MAX(0, seconds-MAX(0,(SELECT elapsed FROM totals WHERE totals.day=session_days.day)-?2)) END WHERE session_id=?1",
                params![session,duration,delta]).map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE sessions SET duration_seconds=?2 WHERE id=?1",
                params![session, duration],
            )
            .map_err(|e| e.to_string())?;
        } else {
            tx.execute("DELETE FROM sessions WHERE id=?1", [session])
                .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "UPDATE games SET total_seconds=MAX(COALESCE(steam_prior,0),total_seconds+?2) WHERE id=?1",
            params![game, delta],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn relocate_file(&self, game: i64, file: &str, rom: bool) -> Result<(), String> {
        let path = Path::new(file);
        if !path.is_absolute() || !path.is_file() {
            return Err("Select an existing file.".into());
        }
        if rom {
            let (_, args) = self.launch_configuration(game)?;
            let previous = args.ok_or("Select a ROM game.")?;
            let mut args: Vec<String> =
                serde_json::from_str(&previous).map_err(|e| e.to_string())?;
            let last = args.last_mut().ok_or("Select a ROM game.")?;
            *last = file.to_owned();
            let updated = serde_json::to_string(&args).map_err(|e| e.to_string())?;
            let changed = self
                .connection()?
                .execute(
                    "UPDATE games SET launch_args=?2 WHERE id=?1 AND launch_args=?3",
                    params![game, updated, previous],
                )
                .map_err(|e| e.to_string())?;
            if changed == 0 {
                return Err("The game configuration changed.".into());
            }
            Ok(())
        } else {
            self.update_game(game, None, file, None, false)
        }
    }

    pub fn delete_game(&self, id: i64) -> Result<(), String> {
        let connection = self.connection()?;
        connection
            .execute("DELETE FROM games WHERE id = ?1", [id])
            .map_err(|error| error.to_string())?;
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn catalog_revision(&self) -> u64 {
        self.catalog_revision.load(Ordering::Acquire)
    }

    pub fn tracked_games(&self) -> Result<Vec<TrackedGame>, String> {
        let connection = self.connection()?;
        let mut query = connection
            .prepare(
                "SELECT id, title, exe_name, exe_path, launch_args IS NOT NULL FROM games
                      WHERE exe_path IS NOT NULL AND exe_path <> '' ORDER BY id",
            )
            .map_err(|error| error.to_string())?;
        let games = query
            .query_map([], |row| {
                Ok(TrackedGame {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    exe_name: row.get(2)?,
                    exe_path: row.get(3)?,
                    is_rom: row.get(4)?,
                })
            })
            .map_err(|error| error.to_string())?;
        games
            .collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn start_session(&self, game_id: i64) -> Result<Option<i64>, String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        // A game can be deleted after the tracker takes its catalog snapshot.
        let inserted = transaction
            .execute(
                "INSERT INTO sessions (game_id, started_at)
                 SELECT id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now') FROM games WHERE id = ?1",
                [game_id],
            )
            .map_err(|error| error.to_string())?;
        if inserted == 0 {
            return Ok(None);
        }
        let session_id = transaction.last_insert_rowid();
        transaction
            .execute(
                "UPDATE games SET last_played = (SELECT started_at FROM sessions WHERE id = ?1)
                 WHERE id = ?2",
                params![session_id, game_id],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(Some(session_id))
    }

    #[cfg(test)]
    pub fn flush_session(&self, id: i64, seconds: i64, finished: bool) -> Result<(), String> {
        self.flush_session_days(id, seconds, finished, &Default::default())
    }

    pub fn flush_session_days(
        &self,
        session_id: i64,
        seconds: i64,
        finished: bool,
        days: &std::collections::HashMap<String, i64>,
    ) -> Result<(), String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        for (day, duration) in days {
            transaction
                .execute(
                    "INSERT INTO session_days (session_id,day,seconds)
                SELECT id,?2,?3 FROM sessions WHERE id=?1 AND ended_at IS NULL
                ON CONFLICT(session_id,day) DO UPDATE SET seconds=excluded.seconds",
                    params![session_id, day, duration],
                )
                .map_err(|e| e.to_string())?;
        }
        // Derive the increment from the committed duration so retries cannot count it twice.
        transaction
            .execute(
                "UPDATE games
                 SET total_seconds = COALESCE(total_seconds, 0) + (?2 - sessions.duration_seconds),
                     last_played = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 FROM sessions WHERE sessions.id = ?1 AND sessions.game_id = games.id
                   AND sessions.ended_at IS NULL",
                params![session_id, seconds],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "UPDATE sessions
                 SET duration_seconds = ?2,
                     ended_at = CASE WHEN ?3 THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now') END
                 WHERE id = ?1 AND ended_at IS NULL",
                params![session_id, seconds, finished],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())
    }
}

fn executable_name(path: &str) -> Result<&str, String> {
    let executable = Path::new(path);
    executable
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|_| executable.is_absolute() && !path.contains('\0'))
        .filter(|_| {
            executable
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        })
        .ok_or_else(|| "Select an executable using its full .exe path.".into())
}

fn migrate_games(connection: &mut Connection) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing = {
        let mut query = transaction.prepare("PRAGMA table_info(games)")?;
        let columns =
            query.query_map([], |row| Ok(row.get::<_, String>(1)?.to_ascii_lowercase()))?;
        columns.collect::<Result<HashSet<_>, _>>()?
    };
    for (column, sql_type) in [
        ("next_rank", "INTEGER"),
        ("steam_prior", "INTEGER"),
        ("sync_at", "TEXT"),
        ("sync_issue", "TEXT"),
        ("steam_app_id", "INTEGER"),
        ("launch_args", "TEXT"),
        ("description", "TEXT"),
        ("genres", "TEXT"),
        ("developer", "TEXT"),
        ("release_date", "TEXT"),
        ("metadata_source", "TEXT"),
        ("metadata_id", "TEXT"),
        ("achievements_checked", "INTEGER NOT NULL DEFAULT 0"),
        ("cover_url", "TEXT"),
        ("banner_url", "TEXT"),
    ] {
        if !existing.contains(column) {
            transaction
                .execute_batch(&format!("ALTER TABLE games ADD COLUMN {column} {sql_type}"))?;
        }
    }
    transaction.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_preserves_existing_games_and_sessions() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("vault.db");
        let phase_one = Connection::open(&file).unwrap();
        phase_one
            .execute_batch(
                &include_str!("schema.sql")
                    .replace("exe_path TEXT,", "exe_path TEXT UNIQUE NOT NULL,"),
            )
            .unwrap();
        phase_one
            .execute_batch(
                r"INSERT INTO games (id, title, exe_name, exe_path, created_at, total_seconds)
             VALUES (9, 'Original', 'Original.exe', 'C:\Games\Original.exe', '2025-01-01', 42);
             INSERT INTO sessions (game_id, started_at, ended_at, duration_seconds)
             VALUES (9, '2025-01-01', '2025-01-02', 42);
             INSERT INTO achievements (id, game_id, title, unlocked) VALUES (19, 9, 'Original trophy', 1);
             CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
             INSERT INTO settings VALUES ('ui_density', 'compact');
             CREATE INDEX games_title_fixture ON games (title);
             UPDATE sqlite_sequence SET seq = 20 WHERE name = 'games';
             ALTER TABLE games ADD COLUMN description TEXT;",
            )
            .unwrap();
        drop(phase_one);

        let migrated = Database::open_file(&file).unwrap();
        let original = migrated.games().unwrap().remove(0);
        assert_eq!(original.title, "Original");
        assert_eq!(original.total_seconds, 42);
        assert_eq!(original.steam_app_id, None);
        assert!(original.genres.is_empty());
        assert_eq!(migrated.game_sessions(9).unwrap()[0].duration_seconds, 42);
        assert_eq!(migrated.achievements(9).unwrap().len(), 1);
        {
            let connection = migrated.connection().unwrap();
            let saved: String = connection
                .query_row(
                    "SELECT value FROM settings WHERE key = 'ui_density'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(saved, "compact");
            assert!(connection
                .prepare("SELECT 1 FROM sqlite_schema WHERE name = 'games_title_fixture'")
                .unwrap()
                .exists([])
                .unwrap());
        }
        let backlog = migrated.add_backlog_game("Backlog One", 100).unwrap();
        assert!(backlog > 20);
        migrated.add_backlog_game("Backlog Two", 101).unwrap();
        assert!(migrated.add_backlog_game("Duplicate", 100).is_err());
        assert_eq!(migrated.launch_configuration(backlog).unwrap().0, None);
        assert_eq!(migrated.tracked_games().unwrap().len(), 1);
        assert!(migrated
            .link_game_executable(backlog, r"C:\Games\Original.exe")
            .is_err());
        migrated
            .link_game_executable(backlog, r"C:\Games\Backlog.exe")
            .unwrap();
        assert_eq!(migrated.tracked_games().unwrap().len(), 2);
        assert_eq!(
            migrated
                .games()
                .unwrap()
                .into_iter()
                .find(|game| game.id == backlog)
                .unwrap()
                .status,
            "Playing"
        );
        migrated.update_game_status(9, "Dropped").unwrap();
        assert!(migrated.update_game_status(9, "Invalid").is_err());
        let details = GameMetadata {
            steam_app_id: Some(620),
            metadata_source: Some("Steam".into()),
            metadata_id: Some("620".into()),
            title: "Portal 2".into(),
            description: Some("A puzzle game".into()),
            genres: vec!["Action".into(), "Adventure".into()],
            developer: Some("Valve".into()),
            release_date: Some("2011".into()),
            cover_path: Some("cover.jpg".into()),
            banner_path: Some("banner.jpg".into()),
            cover_url: Some("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/library_600x900.jpg".into()),
            banner_url: Some("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/header.jpg".into()),
        };
        assert!(migrated.save_metadata(9, &details, None).unwrap());
        assert!(!migrated.save_metadata(9, &details, None).unwrap());
        drop(migrated);

        let reopened = Database::open_file(&file).unwrap();
        let game = reopened
            .games()
            .unwrap()
            .into_iter()
            .find(|game| game.id == 9)
            .unwrap();
        assert_eq!(game.title, "Portal 2");
        assert_eq!(game.status, "Dropped");
        assert_eq!(game.steam_app_id, Some(620));
        assert_eq!(game.genres, ["Action", "Adventure"]);
        assert_eq!(game.cover_path.as_deref(), Some("cover.jpg"));
        assert_eq!(reopened.game_sessions(9).unwrap()[0].duration_seconds, 42);
        let first = reopened
            .add_rom("ROM one", r"C:\Tools\Emulator.exe", &["first.iso".into()])
            .unwrap()
            .unwrap();
        let second = reopened
            .add_rom("ROM two", r"C:\Tools\Emulator.exe", &["second.iso".into()])
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        assert!(reopened
            .add_rom(
                "ROM one again",
                r"C:\Tools\Emulator.exe",
                &["first.iso".into()]
            )
            .unwrap()
            .is_none());
        assert_eq!(
            reopened
                .tracked_games()
                .unwrap()
                .iter()
                .filter(|game| game.is_rom)
                .count(),
            2
        );
    }

    #[test]
    fn session_flushes_increment_totals_once_and_delete_cascades() {
        let database = Database::open_file(Path::new(":memory:")).unwrap();
        let game_id = database
            .add_game("Test Game", r"C:\Games\Test.EXE", "Playing", None)
            .unwrap();
        let session_id = database.start_session(game_id).unwrap().unwrap();

        database.flush_session(session_id, 60, false).unwrap();
        database.flush_session(session_id, 60, false).unwrap();
        database.flush_session(session_id, 68, true).unwrap();
        database.flush_session(session_id, 68, true).unwrap();

        let games = database.games().unwrap();
        assert_eq!(games[0].exe_name, "Test.EXE");
        assert_eq!(games[0].total_seconds, 68);
        assert!(games[0].last_played.is_some());
        let sessions = database.game_sessions(game_id).unwrap();
        assert_eq!(sessions[0].duration_seconds, 68);
        assert!(sessions[0].ended_at.is_some());

        database.delete_game(game_id).unwrap();
        assert!(database.game_sessions(game_id).unwrap().is_empty());
        assert!(database.start_session(game_id).unwrap().is_none());
    }

    #[test]
    fn catalog_backlog_manual_entries_and_rawg_key_round_trip() {
        let database = Database::open_file(Path::new(":memory:")).unwrap();
        let gog_candidate = CatalogCandidate {
            id: "gog:1207658924".into(),
            source: crate::metadata::catalog::CatalogSource::GOG,
            source_id: "1207658924".into(),
            title: "Diablo + Hellfire".into(),
            release_year: Some(1996),
            release_date: Some("1996-12-31".into()),
            developer: Some("Blizzard Entertainment".into()),
            description: Some("Classic ARPG".into()),
            genres: vec!["RPG".into(), "Action".into()],
            platforms: vec!["PC".into()],
            cover_url: None,
            banner_url: None,
            thumbnail_url: None,
            steam_app_id: None,
        };
        let gog_id = database.add_catalog_backlog_entry(&gog_candidate).unwrap();
        assert!(database.add_catalog_backlog_entry(&gog_candidate).is_err());

        let manual_id = database
            .add_manual_backlog_entry("Bloodborne", Some("manual_cover.jpg"), None)
            .unwrap();
        assert!(database
            .add_manual_backlog_entry("bloodborne", None, None)
            .is_err());

        let games = database.games().unwrap();
        let gog_game = games.iter().find(|g| g.id == gog_id).unwrap();
        assert_eq!(gog_game.status, "Backlog");
        assert_eq!(gog_game.exe_path, None);
        assert_eq!(gog_game.metadata_source.as_deref(), Some("GOG"));
        assert_eq!(
            gog_game.developer.as_deref(),
            Some("Blizzard Entertainment")
        );

        let manual_game = games.iter().find(|g| g.id == manual_id).unwrap();
        assert_eq!(manual_game.status, "Backlog");
        assert_eq!(manual_game.cover_path.as_deref(), Some("manual_cover.jpg"));
        assert_eq!(manual_game.metadata_source.as_deref(), Some("Manual"));

        database
            .apply_manual_metadata(gog_id, "Diablo (GOG)", Some("custom.png"), None)
            .unwrap();
        let updated = database
            .games()
            .unwrap()
            .into_iter()
            .find(|g| g.id == gog_id)
            .unwrap();
        assert_eq!(updated.title, "Diablo (GOG)");
        assert_eq!(updated.cover_path.as_deref(), Some("custom.png"));

        assert_eq!(database.rawg_api_key().unwrap(), None);
        database
            .save_integration_settings(&IntegrationSettings {
                rawg_api_key: Some("rawg-secret-123".into()),
                ..IntegrationSettings::default()
            })
            .unwrap();
        assert_eq!(
            database.rawg_api_key().unwrap().as_deref(),
            Some("rawg-secret-123")
        );
        let saved_settings = database.integration_settings().unwrap();
        assert!(saved_settings.has_rawg_api_key);
        assert!(!serde_json::to_string(&saved_settings)
            .unwrap()
            .contains("rawg-secret-123"));
    }
}
