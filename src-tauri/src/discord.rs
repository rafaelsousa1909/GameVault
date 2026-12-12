use crate::{
    db::Database,
    metadata::{safe_public_https_url, ARTWORK_CDN},
    tracker::TrackingStatus,
};
use discord_rich_presence::{
    activity::{Activity, ActivityType, Assets, StatusDisplayType, Timestamps},
    DiscordIpc, DiscordIpcClient,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{io, sync::mpsc, thread, time::Duration};

const BUILTIN_APP_ID: &str = "1577441477959622736";
const LOGO_ASSET_KEY: &str = "gamevault_logo";
const LOGO_TEXT: &str = "GameVault";
const MAX_DISCORD_ASSET_LEN: usize = 256;

#[derive(Deserialize, Serialize)]
pub(crate) struct DiscordSettings {
    pub enabled: bool,
    pub application_id: String,
    #[serde(default, skip_deserializing)]
    pub has_builtin_id: bool,
}

impl DiscordSettings {
    pub fn from_saved(enabled: bool, application_id: String) -> Self {
        Self {
            enabled,
            application_id,
            has_builtin_id: valid_id(BUILTIN_APP_ID),
        }
    }

    fn effective_id(&self) -> Option<&str> {
        let id = self.application_id.trim();
        let id = if id.is_empty() { BUILTIN_APP_ID } else { id };
        (self.enabled && valid_id(id)).then_some(id)
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() >= 17
        && id.bytes().all(|byte| byte.is_ascii_digit())
        && id.parse::<u64>().is_ok_and(|value| value != 0)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PresenceAssets {
    large_image: String,
    large_text: String,
    small_image: Option<&'static str>,
    small_text: Option<&'static str>,
}

fn valid_discord_https_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DISCORD_ASSET_LEN {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file:") || lower.starts_with("asset:") {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    safe_public_https_url(&parsed).then(|| parsed.into())
}

fn discord_hover_text(title: &str) -> String {
    let trimmed = title.trim();
    let count = trimmed.chars().count();
    if count == 0 {
        LOGO_TEXT.into()
    } else if count == 1 {
        format!("{trimmed} ")
    } else {
        trimmed.chars().take(120).collect()
    }
}

fn discord_game_name(title: &str) -> String {
    let trimmed = title.trim();
    let count = trimmed.chars().count();
    if count == 0 {
        LOGO_TEXT.into()
    } else if count == 1 {
        format!("{trimmed} ")
    } else {
        trimmed.chars().take(100).collect()
    }
}

fn resolve_presence_assets(
    game_title: &str,
    cover_url: Option<&str>,
    banner_url: Option<&str>,
    steam_app_id: Option<i64>,
) -> PresenceAssets {
    let public_image = banner_url
        .and_then(valid_discord_https_url)
        .or_else(|| {
            let app_id = u32::try_from(steam_app_id?).ok().filter(|&id| id != 0)?;
            Some(format!("{ARTWORK_CDN}/{app_id}/header.jpg"))
        })
        .or_else(|| cover_url.and_then(valid_discord_https_url));
    let large_text = discord_hover_text(game_title);
    match public_image {
        Some(url) => PresenceAssets {
            large_image: url,
            large_text,
            small_image: Some(LOGO_ASSET_KEY),
            small_text: Some(LOGO_TEXT),
        },
        None => PresenceAssets {
            large_image: LOGO_ASSET_KEY.into(),
            large_text,
            small_image: None,
            small_text: None,
        },
    }
}

enum Update {
    Session(Option<TrackingStatus>),
    Settings,
}

pub(crate) struct Presence(mpsc::Sender<Update>);

impl Presence {
    pub fn start(database: Database) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("gamevault-discord".into())
            .spawn(move || run(database, receiver))?;
        Ok(Self(sender))
    }

    pub fn session(&self, status: Option<TrackingStatus>) {
        let _ = self.0.send(Update::Session(status));
    }

    pub fn refresh(&self) {
        let _ = self.0.send(Update::Settings);
    }
}

fn clear(client: &mut Option<(String, DiscordIpcClient)>) {
    if let Some((_, mut connection)) = client.take() {
        let _ = connection.clear_activity();
    }
}

fn run(database: Database, receiver: mpsc::Receiver<Update>) {
    let mut session = None;
    let mut client = None;
    let mut last_activity = None;
    let mut retry = false;
    loop {
        let update = if retry {
            receiver.recv_timeout(Duration::from_secs(30))
        } else {
            receiver
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        match update {
            Ok(Update::Session(status)) => session = status,
            Ok(Update::Settings) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let settings = database.discord_settings().ok();
        let id = settings.as_ref().and_then(DiscordSettings::effective_id);
        retry = session.is_some() && id.is_some();
        let (Some(status), Some(id)) = (&session, id) else {
            clear(&mut client);
            last_activity = None;
            continue;
        };
        if client
            .as_ref()
            .is_some_and(|(active_id, _)| active_id != id)
        {
            clear(&mut client);
            last_activity = None;
        }
        if client.is_none() {
            let mut connection = DiscordIpcClient::new(id);
            if connection.connect().is_err() {
                continue;
            }
            client = Some((id.into(), connection));
        }
        let portuguese = database.language().is_ok_and(|language| language == "pt");
        let label = if portuguese {
            "Conquistas"
        } else {
            "Achievements"
        };
        let fallback = if portuguese {
            "No GameVault"
        } else {
            "In GameVault"
        };
        let state = match database.achievement_count(status.game_id) {
            Ok((unlocked, total)) if total > 0 => format!("{label}: {unlocked} / {total}"),
            _ => fallback.into(),
        };
        let game_name = discord_game_name(&status.title);
        let (cover_url, banner_url, steam_app_id) = database
            .discord_game_artwork(status.game_id)
            .unwrap_or((None, None, None));
        let assets = resolve_presence_assets(
            &status.title,
            cover_url.as_deref(),
            banner_url.as_deref(),
            steam_app_id,
        );
        let payload = (game_name, state, status.started_epoch, assets);
        if last_activity.as_ref() == Some(&payload) {
            continue;
        }
        let mut activity_assets = Assets::new()
            .large_image(payload.3.large_image.as_str())
            .large_text(payload.3.large_text.as_str());
        if let (Some(small_img), Some(small_txt)) = (payload.3.small_image, payload.3.small_text) {
            activity_assets = activity_assets.small_image(small_img).small_text(small_txt);
        }
        let activity = Activity::new()
            .activity_type(ActivityType::Playing)
            .details(payload.0.as_str())
            .status_display_type(StatusDisplayType::Details)
            .state(payload.1.as_str())
            .timestamps(Timestamps::new().start(payload.2))
            .assets(activity_assets);
        if let Some((_, connection)) = &mut client {
            if connection.set_activity(activity).is_err() {
                clear(&mut client);
                last_activity = None;
            } else {
                last_activity = Some(payload);
            }
        }
    }
    clear(&mut client);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_cover_banner_steam_and_local_fallback_for_discord_assets() {
        let gog = resolve_presence_assets(
            "Cyberpunk 2077",
            Some("https://images.gog-statics.com/cover.jpg"),
            Some("https://images.gog-statics.com/banner.jpg"),
            None,
        );
        assert_eq!(gog.large_image, "https://images.gog-statics.com/banner.jpg");
        assert_eq!(gog.large_text, "Cyberpunk 2077");
        assert_eq!(gog.small_image, Some("gamevault_logo"));
        assert_eq!(gog.small_text, Some("GameVault"));

        let steam_fallback = resolve_presence_assets("Portal 2", None, None, Some(620));
        assert_eq!(
            steam_fallback.large_image,
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/header.jpg"
        );
        assert_eq!(steam_fallback.small_image, Some("gamevault_logo"));
        assert_eq!(steam_fallback.small_text, Some("GameVault"));

        let local_only = resolve_presence_assets(
            "Custom Game",
            Some(r"C:\Games\cache\artwork\manual_1.png"),
            Some("https://asset.localhost/cover.png"),
            None,
        );
        assert_eq!(local_only.large_image, "gamevault_logo");
        assert_eq!(local_only.small_image, None);
        assert_eq!(local_only.small_text, None);

        let file_uri = resolve_presence_assets(
            "Local URI",
            Some("file:///C:/Games/cover.jpg"),
            Some("asset://localhost/cover.jpg"),
            None,
        );
        assert_eq!(file_uri.large_image, "gamevault_logo");
        assert_eq!(file_uri.small_image, None);
    }
}
