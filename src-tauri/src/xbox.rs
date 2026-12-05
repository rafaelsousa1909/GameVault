use crate::{commands::library_only, db::Database, metadata::read_body};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, time::Duration};
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;

const INVALID: &str = "Xbox returned an unexpected response.";
pub(crate) struct Api {
    client: Client,
    key: String,
}
impl Api {
    fn new(key: String) -> Result<Self, String> {
        let key = key.trim();
        if key.is_empty() || key.len() > 512 {
            return Err("Enter your OpenXBL API key.".into());
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "Could not connect to OpenXBL.")?;
        Ok(Self {
            client,
            key: key.into(),
        })
    }
    async fn get(&self, path: &str, token: Option<&str>) -> Result<Value, String> {
        let mut req = self.client.get(format!("https://api.xbl.io/v2/{path}"));
        if let Some(token) = token {
            req = req.query(&[("continuationToken", token)]);
        }
        self.request(req).await
    }

    async fn minutes(&self, title: u32) -> Result<Option<u32>, String> {
        let stats = self
            .get(&format!("achievements/stats/{title}"), None)
            .await?;
        Ok(stat_minutes(&stats))
    }

    async fn request(&self, req: reqwest::RequestBuilder) -> Result<Value, String> {
        let response = req
            .header("X-Authorization", &self.key)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|_| "Could not connect to OpenXBL.")?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(
                    "OpenXBL refused access. Check your key and Xbox privacy settings.".into(),
                )
            }
            StatusCode::TOO_MANY_REQUESTS => {
                return Err("OpenXBL request limit reached. Try again later.".into())
            }
            s if !s.is_success() => return Err("Xbox data is temporarily unavailable.".into()),
            _ => {}
        }
        let bytes = read_body(response, 8 * 1024 * 1024)
            .await
            .map_err(|_| INVALID)?;
        payload(&bytes)
    }
    async fn pages(&self, path: &str, field: &str) -> Result<Vec<Value>, String> {
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut token = None;
        loop {
            let page = self.get(path, token.as_deref()).await?;
            let rows = page[field].as_array().ok_or(INVALID)?;
            result.extend(rows.iter().cloned());
            let next = page
                .pointer("/pagingInfo/continuationToken")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let Some(next) = next else { return Ok(result) };
            if !seen.insert(next.to_owned()) || seen.len() > 500 {
                return Err(INVALID.into());
            }
            token = Some(next.to_owned());
        }
    }
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn payload(bytes: &[u8]) -> Result<Value, String> {
    let mut value: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if let Some(content) = value.get_mut("content") {
        Ok(content.take())
    } else {
        Ok(value)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Title {
    pub id: u32,
    pub name: String,
    pub minutes: Option<u32>,
    pub legacy: bool,
}
impl Title {
    fn parse(v: &Value) -> Option<Self> {
        if v["type"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case("game"))
        {
            return None;
        }
        let id = u32::try_from(number(&v["titleId"])?).ok()?;
        let name = v["name"].as_str()?.trim();
        if name.is_empty() {
            return None;
        }
        let minutes = v
            .pointer("/titleHistory/minutesPlayed")
            .or(v.get("minutesPlayed"))
            .and_then(number)
            .and_then(|n| n.try_into().ok());
        let legacy = v["devices"]
            .as_array()
            .is_some_and(|d| d.iter().any(|s| s.as_str() == Some("Xbox360")));
        Some(Self {
            id,
            name: name.into(),
            minutes,
            legacy,
        })
    }
}
#[derive(Serialize)]
pub(crate) struct History {
    account: String,
    titles: Vec<Title>,
}

#[tauri::command]
pub(crate) async fn xbox_history(window: WebviewWindow, key: String) -> Result<History, String> {
    library_only(&window)?;
    let api = Api::new(key)?;
    let profile = api.get("account", None).await?;
    let account = number(profile.pointer("/profileUsers/0/id").ok_or(INVALID)?)
        .ok_or(INVALID)?
        .to_string();
    let rows = api.pages("titles", "titles").await?;
    let mut titles: Vec<_> = rows.iter().filter_map(Title::parse).collect();
    titles.sort_by_key(|t| t.name.to_lowercase());
    let mut seen = HashSet::new();
    titles.retain(|t| seen.insert(t.id));
    Ok(History { account, titles })
}

fn stat_minutes(v: &Value) -> Option<u32> {
    if v["name"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("MinutesPlayed"))
    {
        if let Some(n) = number(&v["value"]) {
            return n.try_into().ok();
        }
        if let Some(values) = v["values"].as_array() {
            return values
                .iter()
                .find_map(|s| number(&s["value"]).and_then(|n| n.try_into().ok()));
        }
    }
    match v {
        Value::Array(a) => a.iter().find_map(stat_minutes),
        Value::Object(o) => o.values().find_map(stat_minutes),
        _ => None,
    }
}

pub(crate) struct Award {
    pub id: String,
    pub name: String,
    pub description: String,
    pub unlocked: bool,
    pub date: Option<String>,
}
impl Award {
    fn parse(v: &Value) -> Option<Self> {
        let id = v.get("id").or(v.get("achievementId"))?;
        let id = id
            .as_str()
            .map(str::to_owned)
            .or_else(|| number(id).map(|n| n.to_string()))?;
        let name = v["name"]
            .as_str()
            .or(v["achievementName"].as_str())?
            .to_owned();
        let date = v
            .pointer("/progression/timeUnlocked")
            .or(v.get("timeUnlocked"))
            .and_then(Value::as_str)
            .filter(|s| !s.starts_with("0001-"))
            .map(str::to_owned);
        let unlocked = v["progressState"] == "Achieved"
            || v["unlocked"] == true
            || v["isAchieved"] == true
            || date.is_some();
        let description = if unlocked {
            v["description"].as_str()
        } else {
            v["lockedDescription"]
                .as_str()
                .or(v["description"].as_str())
        };
        Some(Self {
            id,
            name,
            description: description.unwrap_or("").into(),
            unlocked,
            date,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct ImportResult {
    minutes: Option<u32>,
    awards: Option<usize>,
    warnings: Vec<String>,
}

#[tauri::command]
pub(crate) async fn import_xbox_title(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    key: String,
    account: String,
    title: Title,
) -> Result<ImportResult, String> {
    library_only(&window)?;
    let xuid = account.parse::<u64>().map_err(|_| INVALID)?;
    if title.name.trim().is_empty() {
        return Err(INVALID.into());
    }
    let api = Api::new(key)?;
    let path = if title.legacy {
        format!("achievements/x360/{xuid}/title/{}", title.id)
    } else {
        format!("achievements/title/{}", title.id)
    };
    let mut warnings = Vec::new();
    let awards = match api.pages(&path, "achievements").await {
        Ok(rows) => match rows.iter().map(Award::parse).collect::<Option<Vec<_>>>() {
            Some(items) => Some(items),
            None => {
                warnings.push(INVALID.into());
                None
            }
        },
        Err(e) => {
            warnings.push(e);
            None
        }
    };
    let minutes = match title.minutes {
        Some(n) => Some(n),
        None if warnings
            .iter()
            .any(|w| w.contains("request limit") || w.contains("refused access")) =>
        {
            None
        }
        None => match api.minutes(title.id).await {
            Ok(minutes) => minutes,
            Err(e) => {
                if !warnings.contains(&e) {
                    warnings.push(e);
                }
                None
            }
        },
    };
    let count = awards.as_ref().map(Vec::len);
    let game_id = database.save_xbox(xuid, &title, minutes, awards.as_deref())?;
    let _ = app.emit("library-stats-changed", ());
    let _ = app.emit("achievements-changed", Some(game_id));
    Ok(ImportResult {
        minutes,
        awards: count,
        warnings,
    })
}

#[tauri::command]
pub(crate) fn open_xbox_key_page(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    library_only(&window)?;
    app.opener()
        .open_url("https://xbl.io/", None::<&str>)
        .map_err(|_| "Could not open OpenXBL.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_openxbl_envelopes_and_typed_stats() {
        let history=payload(br#"{"content":{"titles":[{"titleId":"123","name":"Example","type":"Game","devices":["Xbox360"]}]},"code":200}"#).unwrap();
        let title = Title::parse(&history["titles"][0]).unwrap();
        assert_eq!(title.id, 123);
        assert!(title.legacy);
        assert_eq!(title.minutes, None);
        assert!(Title::parse(&json!({"titleId":"456","name":"Video","type":"App"})).is_none());
        let stats = json!({"statlistscollection":[{"stats":[{"name":"Other","value":"1"},{"name":"MinutesPlayed","value":"120"}]}]});
        assert_eq!(stat_minutes(&stats), Some(120));
        assert_eq!(stat_minutes(&json!({"statlistscollection":[]})), None);
    }

    #[test]
    fn reads_legacy_and_current_achievements_without_unlocking_locked_entries() {
        let legacy = Award::parse(&json!({"id":4,"name":"First","unlocked":true})).unwrap();
        assert!(legacy.unlocked);
        let locked=Award::parse(&json!({"id":"5","name":"Second","progressState":"NotStarted","progression":{"timeUnlocked":"0001-01-01T00:00:00Z"},"lockedDescription":"Keep playing"})).unwrap();
        assert!(!locked.unlocked);
        assert_eq!(locked.description, "Keep playing");
        let unlocked=Award::parse(&json!({"id":"5","name":"Second","progressState":"Achieved","progression":{"timeUnlocked":"2025-01-01T10:00:00Z"}})).unwrap();
        assert!(unlocked.unlocked && unlocked.date.is_some());
    }
}
