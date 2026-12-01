use crate::{db::Database, tracker::TrackingStatus};
use discord_rich_presence::{
    activity::{Activity, Timestamps},
    DiscordIpc, DiscordIpcClient,
};
use serde::{Deserialize, Serialize};
use std::{io, sync::mpsc, thread, time::Duration};

const BUILTIN_APP_ID: &str = match option_env!("GAMEVAULT_DISCORD_APP_ID") {
    Some(id) => id,
    None => "",
};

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
        let detail = if portuguese { "A jogar" } else { "Playing" };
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
        let details: String = format!("{detail} {}", status.title)
            .chars()
            .take(100)
            .collect();
        let payload = (details, state, status.started_epoch);
        if last_activity.as_ref() == Some(&payload) {
            continue;
        }
        let activity = Activity::new()
            .details(payload.0.as_str())
            .state(payload.1.as_str())
            .timestamps(Timestamps::new().start(payload.2));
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
