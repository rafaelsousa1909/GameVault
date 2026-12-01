use super::{Connection, Database, OptionalExtension, TransactionBehavior};
use rusqlite::{params, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const GAME_RULES: [(&str, &str, &str); 4] = [
    (
        "gamevault:first-hour",
        "First Hour",
        "Play this game for 1 hour.",
    ),
    (
        "gamevault:dedicated",
        "Dedicated",
        "Play this game for 10 hours.",
    ),
    (
        "gamevault:veteran",
        "Veteran",
        "Play this game for 50 hours.",
    ),
    (
        "gamevault:marathon",
        "Marathon",
        "Play this game for 4 hours in a single session.",
    ),
];
const GLOBAL_RULES: [(&str, &str, &str); 2] = [
    (
        "gamevault:collector",
        "Collector",
        "Add 5 games to your library.",
    ),
    (
        "gamevault:night-owl",
        "Night Owl",
        "Play a game between 02:00 and 05:00 local time.",
    ),
];

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct IntegrationSettings {
    #[serde(default, skip_deserializing)]
    pub has_steam_api_key: bool,
    #[serde(default, skip_serializing)]
    pub steam_api_key: Option<String>,
    pub steam_id_64: String,
    pub custom_emulator_paths: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Achievement {
    id: i64,
    game_id: Option<i64>,
    api_name: Option<String>,
    title: String,
    description: Option<String>,
    icon_path: Option<String>,
    icon_gray_path: Option<String>,
    source: String,
    unlocked: bool,
    unlocked_at: Option<String>,
}

pub(crate) struct AchievementWrite {
    pub api_name: String,
    pub title: String,
    pub description: Option<String>,
    pub icon_path: Option<String>,
    pub icon_gray_path: Option<String>,
    pub source: &'static str,
    pub has_definition: bool,
    pub unlocked: bool,
    pub unlock_epoch: Option<i64>,
}

#[derive(Clone, Serialize)]
pub(crate) struct Unlock {
    pub game_id: Option<i64>,
    pub game_title: String,
    pub title: String,
    pub icon_path: Option<String>,
    #[serde(skip)]
    pub is_milestone: bool,
}

pub(super) fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing = {
        let mut query = transaction.prepare("PRAGMA table_info(achievements)")?;
        let columns =
            query.query_map([], |row| Ok(row.get::<_, String>(1)?.to_ascii_lowercase()))?;
        columns.collect::<Result<HashSet<_>, _>>()?
    };
    for (name, declaration) in [
        ("game_id", "INTEGER REFERENCES games(id) ON DELETE CASCADE"),
        ("api_name", "TEXT"),
        ("title", "TEXT NOT NULL DEFAULT ''"),
        ("description", "TEXT"),
        ("icon_path", "TEXT"),
        ("icon_gray_path", "TEXT"),
        ("source", "TEXT NOT NULL DEFAULT 'custom'"),
        ("unlocked", "INTEGER NOT NULL DEFAULT 0"),
        ("unlocked_at", "TEXT"),
    ] {
        if !existing.contains(name) {
            transaction.execute_batch(&format!(
                "ALTER TABLE achievements ADD COLUMN {name} {declaration}"
            ))?;
        }
    }
    if !existing.contains("api_name") && existing.contains("external_id") {
        // Keep legacy rows intact and adopt identifiers only if their ownership is unambiguous.
        transaction.execute_batch(
            "UPDATE achievements AS a SET api_name = external_id
             WHERE external_id IS NOT NULL AND trim(external_id) <> ''
               AND NOT EXISTS (SELECT 1 FROM achievements AS b
                   WHERE b.game_id IS a.game_id AND b.external_id = a.external_id AND b.id <> a.id);"
        )?;
    }
    transaction.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS achievements_game_api
             ON achievements(game_id, api_name) WHERE api_name IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS achievements_global_api
             ON achievements(api_name) WHERE game_id IS NULL AND api_name IS NOT NULL;
         CREATE INDEX IF NOT EXISTS achievements_game ON achievements(game_id);
         CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);",
    )?;
    transaction.commit()
}

impl Database {
    pub fn achievement_count(&self, game_id: i64) -> Result<(i64, i64), String> {
        self.connection()?.query_row(
            "SELECT COUNT(CASE WHEN unlocked = 1 THEN 1 END), COUNT(*) FROM achievements WHERE game_id = ?1",
            [game_id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).map_err(|error| error.to_string())
    }

    pub fn integration_settings(&self) -> Result<IntegrationSettings, String> {
        let connection = self.connection()?;
        let mut settings = IntegrationSettings::default();
        let mut query = connection
            .prepare_cached(
                "SELECT key, CAST(value AS TEXT) FROM settings
             WHERE key IN ('steam_api_key', 'steam_id_64', 'custom_emulator_paths')",
            )
            .map_err(|error| error.to_string())?;
        let mut rows = query.query([]).map_err(|error| error.to_string())?;
        while let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let key: String = row.get(0).map_err(|error| error.to_string())?;
            let value: Option<String> = row.get(1).map_err(|error| error.to_string())?;
            let value = value.unwrap_or_default();
            match key.as_str() {
                "steam_api_key" if !value.trim().is_empty() => {
                    settings.has_steam_api_key = true;
                    settings.steam_api_key = Some(value);
                }
                "steam_id_64" => settings.steam_id_64 = value,
                "custom_emulator_paths" => {
                    settings.custom_emulator_paths =
                        serde_json::from_str(&value).unwrap_or_else(|_| {
                            value
                                .lines()
                                .map(str::trim)
                                .filter(|line| !line.is_empty())
                                .map(str::to_owned)
                                .collect()
                        });
                }
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_integration_settings(&self, settings: &IntegrationSettings) -> Result<(), String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let paths = serde_json::to_string(&settings.custom_emulator_paths)
            .map_err(|error| error.to_string())?;
        for (key, value) in [
            ("steam_api_key", settings.steam_api_key.as_deref()),
            ("steam_id_64", Some(settings.steam_id_64.as_str())),
            ("custom_emulator_paths", Some(paths.as_str())),
        ] {
            if let Some(value) = value {
                super::preferences::write_setting(&transaction, key, value)
                    .map_err(|error| error.to_string())?;
            }
        }
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn achievement_games(&self, app_id: u32) -> Result<Vec<i64>, String> {
        let connection = self.connection()?;
        let mut query = connection
            .prepare_cached("SELECT id FROM games WHERE steam_app_id = ?1")
            .map_err(|error| error.to_string())?;
        let rows = query
            .query_map([app_id], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<_, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn achievements(&self, game_id: i64) -> Result<Vec<Achievement>, String> {
        let connection = self.connection()?;
        achievement_rows(&connection, Some(game_id)).map_err(|error| error.to_string())
    }

    pub fn initialize_milestones(&self) -> Result<bool, String> {
        let (night_owl, _) = self.library_milestones(false)?;
        for game in self.tracked_games()? {
            self.game_milestones(game.id, 0)?;
        }
        Ok(night_owl)
    }

    pub fn write_achievements(
        &self,
        game_id: i64,
        app_id: u32,
        entries: &[AchievementWrite],
        notify_since: Option<i64>,
    ) -> Result<Vec<Unlock>, String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let title: Option<String> = transaction
            .query_row(
                "SELECT title FROM games WHERE id = ?1 AND steam_app_id = ?2",
                params![game_id, app_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let Some(title) = title else {
            return Ok(Vec::new());
        };
        let mut unlocks = Vec::new();
        for entry in entries {
            if let Some(unlock) = write_entry(&transaction, Some(game_id), &title, entry)
                .map_err(|error| error.to_string())?
            {
                if notify_since
                    .is_none_or(|since| entry.unlock_epoch.is_some_and(|epoch| epoch >= since))
                {
                    unlocks.push(unlock);
                }
            }
        }
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(unlocks)
    }

    pub fn game_milestones(
        &self,
        game_id: i64,
        session_seconds: i64,
    ) -> Result<Vec<Unlock>, String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let game: Option<(String, i64, i64)> = transaction.query_row(
            "SELECT title, COALESCE(total_seconds,0),
                    COALESCE((SELECT MAX(duration_seconds) FROM sessions WHERE game_id = games.id), 0)
             FROM games WHERE id = ?1",
            [game_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        ).optional().map_err(|error| error.to_string())?;
        let Some((title, total, longest)) = game else {
            return Ok(Vec::new());
        };
        let conditions = [
            total >= 3600,
            total >= 36_000,
            total >= 180_000,
            longest.max(session_seconds) >= 14_400,
        ];
        let unlocks = write_rules(
            &transaction,
            Some(game_id),
            &title,
            GAME_RULES.into_iter().zip(conditions),
        )
        .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(unlocks)
    }

    // Return Night Owl's state so the tracker can stop checking the clock after it unlocks.
    pub fn library_milestones(&self, night: bool) -> Result<(bool, Vec<Unlock>), String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let count: i64 = transaction
            .query_row("SELECT COUNT(*) FROM games", [], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        let unlocks = write_rules(
            &transaction,
            None,
            "GameVault",
            GLOBAL_RULES.into_iter().zip([count >= 5, night]),
        )
        .map_err(|error| error.to_string())?;
        let night_owl = transaction
            .query_row(
                "SELECT unlocked FROM achievements WHERE game_id IS NULL AND api_name = ?1",
                [GLOBAL_RULES[1].0],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok((night_owl, unlocks))
    }
}

pub(super) fn achievement_rows(
    connection: &Connection,
    game_id: Option<i64>,
) -> rusqlite::Result<Vec<Achievement>> {
    let mut query = connection.prepare_cached(
        "SELECT id, game_id, api_name, title, description, icon_path, icon_gray_path, source, unlocked, unlocked_at
         FROM achievements WHERE game_id = ?1 OR game_id IS NULL
         ORDER BY unlocked DESC, title COLLATE NOCASE, id",
    )?;
    let rows = query.query_map([game_id], |row| {
        Ok(Achievement {
            id: row.get(0)?,
            game_id: row.get(1)?,
            api_name: row.get(2)?,
            title: row.get(3)?,
            description: row.get(4)?,
            icon_path: row.get(5)?,
            icon_gray_path: row.get(6)?,
            source: row.get(7)?,
            unlocked: row.get(8)?,
            unlocked_at: row.get(9)?,
        })
    })?;
    rows.collect()
}

fn write_rules(
    transaction: &Transaction<'_>,
    game_id: Option<i64>,
    game_title: &str,
    rules: impl IntoIterator<Item = ((&'static str, &'static str, &'static str), bool)>,
) -> rusqlite::Result<Vec<Unlock>> {
    let mut unlocks = Vec::new();
    for ((api_name, title, description), unlocked) in rules {
        let entry = AchievementWrite {
            api_name: api_name.into(),
            title: title.into(),
            description: Some(description.into()),
            icon_path: None,
            icon_gray_path: None,
            source: "milestone",
            has_definition: false,
            unlocked,
            unlock_epoch: None,
        };
        unlocks.extend(write_entry(transaction, game_id, game_title, &entry)?);
    }
    Ok(unlocks)
}

fn write_entry(
    transaction: &Transaction<'_>,
    game_id: Option<i64>,
    game_title: &str,
    entry: &AchievementWrite,
) -> rusqlite::Result<Option<Unlock>> {
    transaction.prepare_cached(
        "INSERT INTO achievements(game_id, api_name, title, description, icon_path, icon_gray_path, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT DO NOTHING"
    )?.execute(params![game_id, entry.api_name, entry.title, entry.description, entry.icon_path, entry.icon_gray_path, entry.source])?;
    if entry.has_definition {
        transaction
            .prepare_cached(
                "UPDATE achievements SET title = ?3, description = COALESCE(?4, description),
                 icon_path = COALESCE(?5, icon_path), icon_gray_path = COALESCE(?6, icon_gray_path),
                 source = CASE WHEN unlocked = 0 THEN 'steam' ELSE source END
             WHERE game_id IS ?1 AND api_name = ?2",
            )?
            .execute(params![
                game_id,
                entry.api_name,
                entry.title,
                entry.description,
                entry.icon_path,
                entry.icon_gray_path
            ])?;
    }
    if !entry.unlocked {
        return Ok(None);
    }
    transaction.prepare_cached(
        "UPDATE achievements SET unlocked = 1, source = ?3,
             unlocked_at = COALESCE(strftime('%Y-%m-%dT%H:%M:%fZ', ?4, 'unixepoch'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
         WHERE game_id IS ?1 AND api_name = ?2 AND unlocked = 0
         RETURNING title, icon_path"
    )?.query_row(params![game_id, entry.api_name, entry.source, entry.unlock_epoch], |row| Ok(Unlock {
        game_id, game_title: game_title.into(), title: row.get(0)?, icon_path: row.get(1)?,
        is_milestone: entry.source == "milestone",
    })).optional()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_keeps_legacy_data_and_sources_share_one_unlock() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vault.db");
        let legacy = Connection::open(&path).unwrap();
        legacy.execute_batch(include_str!("../schema.sql")).unwrap();
        legacy.execute_batch(
            r"ALTER TABLE games ADD COLUMN steam_app_id INTEGER;
              CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
              INSERT INTO settings VALUES ('ui_density','compact'), ('steam_api_key','fixture-key');
              INSERT INTO games(id,title,exe_name,exe_path,steam_app_id,created_at)
                  VALUES(10,'Fixture','Game.exe','C:\Games\Game.exe',620,'2026-01-01');
              INSERT INTO sessions(game_id,started_at,duration_seconds) VALUES(10,'2026-01-01',42);
              INSERT INTO achievements(game_id,title,external_id) VALUES(10,'Legacy title','FIRST');"
        ).unwrap();
        drop(legacy);
        let db = Database::open_file(&path).unwrap();
        let settings = db.integration_settings().unwrap();
        assert!(settings.has_steam_api_key);
        assert!(!serde_json::to_string(&settings)
            .unwrap()
            .contains("fixture-key"));
        assert_eq!(db.game_sessions(10).unwrap().len(), 1);
        let setting: String = db
            .connection()
            .unwrap()
            .query_row(
                "SELECT value FROM settings WHERE key='ui_density'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(setting, "compact");

        let local = crate::achievements::unlocked_entry("FIRST".into(), "local_emu");
        assert_eq!(
            db.write_achievements(10, 620, &[local], None)
                .unwrap()
                .len(),
            1
        );
        let steam = AchievementWrite {
            api_name: "FIRST".into(),
            title: "Steam title".into(),
            description: None,
            icon_path: Some("first.jpg".into()),
            icon_gray_path: None,
            source: "steam",
            has_definition: true,
            unlocked: true,
            unlock_epoch: Some(1_700_000_000),
        };
        assert!(db
            .write_achievements(10, 620, &[steam], None)
            .unwrap()
            .is_empty());
        let rows = db.achievements(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Steam title");
        assert_eq!(rows[0].source, "local_emu");
        assert!(rows[0].unlocked);
    }

    #[test]
    fn milestones_are_awarded_once_at_thresholds() {
        let db = Database::open_file(std::path::Path::new(":memory:")).unwrap();
        for id in 1..=5 {
            db.add_game(
                "Fixture",
                &format!(r"C:\Games\Game{id}.exe"),
                "Playing",
                None,
            )
            .unwrap();
        }
        let (night, global) = db.library_milestones(false).unwrap();
        assert!(!night);
        assert_eq!(global[0].title, "Collector");
        let session = db.start_session(1).unwrap().unwrap();
        db.flush_session(session, 3_599, false).unwrap();
        assert!(db.game_milestones(1, 3_599).unwrap().is_empty());
        db.flush_session(session, 180_000, false).unwrap();
        assert_eq!(db.game_milestones(1, 180_000).unwrap().len(), 4);
        assert!(db.game_milestones(1, 180_000).unwrap().is_empty());
        let (night, global) = db.library_milestones(true).unwrap();
        assert!(night);
        assert_eq!(global[0].title, "Night Owl");
        assert!(db.library_milestones(true).unwrap().1.is_empty());
    }
}
