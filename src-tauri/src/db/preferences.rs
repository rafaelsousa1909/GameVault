use super::Database;
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

const PRESETS: [&str; 5] = [
    "obsidian",
    "pure-oled",
    "neon-flux",
    "crimson",
    "emerald-stealth",
];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct ThemeSettings {
    pub preset: String,
    pub accent_primary: Option<String>,
    pub accent_secondary: Option<String>,
    pub bg_base: Option<String>,
    pub glow_enabled: bool,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            preset: "obsidian".into(),
            accent_primary: None,
            accent_secondary: None,
            bg_base: None,
            glow_enabled: true,
        }
    }
}

impl ThemeSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !PRESETS.contains(&self.preset.as_str()) {
            return Err("Choose a supported theme preset.".into());
        }
        if [&self.accent_primary, &self.accent_secondary, &self.bg_base]
            .into_iter()
            .flatten()
            .any(|color| !valid_color(color))
        {
            return Err("Custom colors must use the #RRGGBB format.".into());
        }
        Ok(())
    }
}

impl Database {
    pub fn onboarding_required(&self) -> Result<bool, String> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let completed: Option<String> = tx
            .query_row(
                "SELECT CAST(value AS TEXT) FROM settings WHERE key = 'onboarding_completed'",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .flatten();
        if let Some(value) = completed {
            return Ok(value != "true");
        }
        let existing: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games) OR EXISTS(
               SELECT 1 FROM settings WHERE key = 'steam_api_key' AND TRIM(value) <> ''
             )",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        write_setting(
            &tx,
            "onboarding_completed",
            if existing { "true" } else { "false" },
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(!existing)
    }

    pub fn finish_onboarding(
        &self,
        theme: &ThemeSettings,
        api_key: Option<&str>,
        steam_id: Option<&str>,
    ) -> Result<(), String> {
        theme.validate()?;
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_theme(&tx, theme).map_err(|error| error.to_string())?;
        for (key, value) in [("steam_api_key", api_key), ("steam_id_64", steam_id)] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                write_setting(&tx, key, value).map_err(|error| error.to_string())?;
            }
        }
        write_setting(&tx, "onboarding_completed", "true").map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn discord_settings(&self) -> Result<crate::discord::DiscordSettings, String> {
        let connection = self.connection()?;
        let read = |key| -> rusqlite::Result<Option<String>> {
            connection
                .query_row(
                    "SELECT CAST(value AS TEXT) FROM settings WHERE key = ?1",
                    [key],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .map(Option::flatten)
        };
        let enabled = read("discord_rpc_enabled").map_err(|error| error.to_string())?;
        let id = read("discord_application_id").map_err(|error| error.to_string())?;
        Ok(crate::discord::DiscordSettings::from_saved(
            !matches!(enabled.as_deref(), Some("0" | "false")),
            id.unwrap_or_default(),
        ))
    }

    pub fn save_discord_settings(
        &self,
        settings: &crate::discord::DiscordSettings,
    ) -> Result<(), String> {
        let id = settings.application_id.trim();
        if !id.is_empty() && !crate::discord::valid_id(id) {
            return Err("Enter a valid Discord Application ID.".into());
        }
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_setting(
            &tx,
            "discord_rpc_enabled",
            if settings.enabled { "1" } else { "0" },
        )
        .and_then(|_| write_setting(&tx, "discord_application_id", id))
        .and_then(|_| tx.commit())
        .map_err(|error| error.to_string())
    }

    pub fn language(&self) -> Result<String, String> {
        let value: Option<String> = self
            .connection()?
            .query_row(
                "SELECT CAST(value AS TEXT) FROM settings WHERE key = 'language'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .flatten();
        Ok(if value.as_deref() == Some("pt") {
            "pt"
        } else {
            "en"
        }
        .into())
    }

    pub fn save_language(&self, language: &str) -> Result<(), String> {
        if !matches!(language, "en" | "pt") {
            return Err("Choose a supported language.".into());
        }
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_setting(&transaction, "language", language).map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn theme_preferences(&self) -> Result<ThemeSettings, String> {
        let connection = self.connection()?;
        let mut settings = ThemeSettings::default();
        let mut query = connection.prepare_cached(
            "SELECT key, CAST(value AS TEXT) FROM settings WHERE key IN
             ('theme_preset','theme_accent_primary','theme_accent_secondary','theme_bg_base','theme_glow_enabled')",
        ).map_err(|error| error.to_string())?;
        let mut rows = query.query([]).map_err(|error| error.to_string())?;
        while let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let key: String = row.get(0).map_err(|error| error.to_string())?;
            let value: Option<String> = row.get(1).map_err(|error| error.to_string())?;
            let Some(value) = value else { continue };
            match key.as_str() {
                "theme_preset" if PRESETS.contains(&value.as_str()) => settings.preset = value,
                "theme_accent_primary" if valid_color(&value) => {
                    settings.accent_primary = Some(value)
                }
                "theme_accent_secondary" if valid_color(&value) => {
                    settings.accent_secondary = Some(value)
                }
                "theme_bg_base" if valid_color(&value) => settings.bg_base = Some(value),
                "theme_glow_enabled" if value == "0" || value == "false" => {
                    settings.glow_enabled = false
                }
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_theme_preferences(&self, theme: &ThemeSettings) -> Result<(), String> {
        theme.validate()?;
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_theme(&transaction, theme).map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn save_autostart_enabled(&self, enabled: bool) -> Result<(), String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_setting(
            &transaction,
            "autostart_enabled",
            if enabled { "1" } else { "0" },
        )
        .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn gdrive_settings(&self) -> Result<crate::gdrive::StoredGoogleDrive, String> {
        let connection = self.connection()?;
        let mut out = crate::gdrive::StoredGoogleDrive::default();
        let mut query = connection
            .prepare_cached(
                "SELECT key, CAST(value AS TEXT) FROM settings WHERE key IN (
                    'gdrive_client_id','gdrive_client_secret','gdrive_refresh_token',
                    'gdrive_account_email','gdrive_file_id','gdrive_auto_backup','gdrive_last_backup_at'
                )",
            )
            .map_err(|error| error.to_string())?;
        let mut rows = query.query([]).map_err(|error| error.to_string())?;
        while let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let key: String = row.get(0).map_err(|error| error.to_string())?;
            let value: Option<String> = row.get(1).map_err(|error| error.to_string())?;
            let value = value.unwrap_or_default();
            match key.as_str() {
                "gdrive_client_id" => out.client_id = value,
                "gdrive_client_secret" => out.client_secret = value,
                "gdrive_refresh_token" => out.refresh_token = value,
                "gdrive_account_email" if !value.trim().is_empty() => {
                    out.account_email = Some(value)
                }
                "gdrive_file_id" if !value.trim().is_empty() => out.file_id = Some(value),
                "gdrive_auto_backup" => out.auto_backup = matches!(value.as_str(), "1" | "true"),
                "gdrive_last_backup_at" if !value.trim().is_empty() => {
                    out.last_backup_at = Some(value)
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn save_gdrive_config(
        &self,
        client_id: &str,
        client_secret: Option<&str>,
        auto_backup: bool,
    ) -> Result<(), String> {
        let trimmed_id = client_id.trim();
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_setting(&tx, "gdrive_client_id", trimmed_id).map_err(|error| error.to_string())?;
        if let Some(secret) = client_secret {
            let trimmed = secret.trim();
            if !trimmed.is_empty() {
                write_setting(&tx, "gdrive_client_secret", trimmed)
                    .map_err(|error| error.to_string())?;
            }
        }
        write_setting(
            &tx,
            "gdrive_auto_backup",
            if auto_backup { "1" } else { "0" },
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn save_gdrive_tokens(
        &self,
        refresh_token: &str,
        email: Option<&str>,
    ) -> Result<(), String> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_setting(&tx, "gdrive_refresh_token", refresh_token)
            .map_err(|error| error.to_string())?;
        write_setting(&tx, "gdrive_account_email", email.unwrap_or(""))
            .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn save_gdrive_backup_state(&self, file_id: &str, last_backup_at: &str) -> Result<(), String> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        write_setting(&tx, "gdrive_file_id", file_id).map_err(|error| error.to_string())?;
        write_setting(&tx, "gdrive_last_backup_at", last_backup_at)
            .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn disconnect_gdrive(&self) -> Result<(), String> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        tx.execute(
            "DELETE FROM settings WHERE key IN ('gdrive_refresh_token','gdrive_account_email','gdrive_file_id')",
            [],
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())
    }
}

fn write_theme(transaction: &Transaction<'_>, theme: &ThemeSettings) -> rusqlite::Result<()> {
    for (key, value) in [
        ("theme_preset", theme.preset.as_str()),
        (
            "theme_accent_primary",
            theme.accent_primary.as_deref().unwrap_or_default(),
        ),
        (
            "theme_accent_secondary",
            theme.accent_secondary.as_deref().unwrap_or_default(),
        ),
        (
            "theme_bg_base",
            theme.bg_base.as_deref().unwrap_or_default(),
        ),
        (
            "theme_glow_enabled",
            if theme.glow_enabled { "1" } else { "0" },
        ),
    ] {
        write_setting(transaction, key, value)?;
    }
    Ok(())
}

pub(super) fn write_setting(
    transaction: &Transaction<'_>,
    key: &str,
    value: &str,
) -> rusqlite::Result<()> {
    // Older installations can have a settings table without a unique constraint.
    if transaction.execute(
        "UPDATE settings SET value = ?2 WHERE key = ?1",
        params![key, value],
    )? == 0
    {
        transaction.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }
    Ok(())
}

fn valid_color(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|digits| {
        digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn onboarding_skips_existing_users_and_preserves_settings_on_completion() {
        let fresh = Database::open_file(Path::new(":memory:")).unwrap();
        assert!(fresh.onboarding_required().unwrap());
        assert!(fresh.onboarding_required().unwrap());
        let theme = ThemeSettings {
            preset: "pure-oled".into(),
            ..ThemeSettings::default()
        };
        fresh
            .finish_onboarding(&theme, Some("fixture-key"), Some("42"))
            .unwrap();
        assert!(!fresh.onboarding_required().unwrap());
        assert_eq!(fresh.theme_preferences().unwrap(), theme);
        fresh.finish_onboarding(&theme, None, None).unwrap();
        let steam = fresh.integration_settings().unwrap();
        assert!(steam.has_steam_api_key);
        assert_eq!(steam.steam_id_64, "42");

        let legacy_library = Database::open_file(Path::new(":memory:")).unwrap();
        legacy_library
            .add_backlog_game("Existing game", 620)
            .unwrap();
        assert!(!legacy_library.onboarding_required().unwrap());

        let legacy_key = Database::open_file(Path::new(":memory:")).unwrap();
        legacy_key
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('steam_api_key', 'fixture-key')",
                [],
            )
            .unwrap();
        assert!(!legacy_key.onboarding_required().unwrap());
        legacy_key
            .connection()
            .unwrap()
            .execute(
                "UPDATE settings SET value = 'false' WHERE key = 'onboarding_completed'",
                [],
            )
            .unwrap();
        assert!(legacy_key.onboarding_required().unwrap());
    }

    #[test]
    fn language_round_trips_in_a_legacy_settings_table() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vault.db");
        let legacy = rusqlite::Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE settings (key TEXT, value TEXT);
            INSERT INTO settings VALUES ('theme_preset', 'pure-oled');",
            )
            .unwrap();
        drop(legacy);
        let database = Database::open_file(&path).unwrap();
        assert_eq!(database.language().unwrap(), "en");
        database.save_language("pt").unwrap();
        drop(database);
        let database = Database::open_file(&path).unwrap();
        assert_eq!(database.language().unwrap(), "pt");
        assert_eq!(database.theme_preferences().unwrap().preset, "pure-oled");
        assert!(database.save_language("pt-BR").is_err());
        database.save_language("en").unwrap();
        assert_eq!(database.language().unwrap(), "en");
    }

    #[test]
    fn theme_round_trips_without_replacing_unrelated_settings() {
        let database = Database::open_file(Path::new(":memory:")).unwrap();
        database.connection().unwrap().execute(
            "INSERT INTO settings (key, value) VALUES ('custom_emulator_paths', '[\"D:/Saves\"]')", [],
        ).unwrap();
        assert_eq!(
            database.theme_preferences().unwrap(),
            ThemeSettings::default()
        );
        let mut theme = ThemeSettings {
            preset: "pure-oled".into(),
            bg_base: Some("#000000".into()),
            accent_primary: Some("#17FD50".into()),
            accent_secondary: None,
            glow_enabled: false,
        };
        database.save_theme_preferences(&theme).unwrap();
        assert_eq!(database.theme_preferences().unwrap(), theme);
        theme.accent_primary = Some("red; background:black".into());
        assert!(database.save_theme_preferences(&theme).is_err());
        assert_eq!(
            database
                .integration_settings()
                .unwrap()
                .custom_emulator_paths,
            ["D:/Saves"]
        );
    }
}
