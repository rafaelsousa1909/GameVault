use crate::{
    achievements::{playing_since, publish, unlocked_entry, valid_api_name},
    db::Database,
};
use notify::{event::ModifyKind, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;
use walkdir::WalkDir;

const DEBOUNCE: Duration = Duration::from_millis(220);
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct EmulatorWatcher(mpsc::Sender<Message>);

enum Message {
    Refresh,
    Fs(notify::Result<Event>),
}

impl EmulatorWatcher {
    pub fn start(app: AppHandle, database: Database) -> io::Result<Self> {
        let (sender, events) = mpsc::channel();
        let callback = sender.clone();
        let watcher = notify::recommended_watcher(move |event| {
            let _ = callback.send(Message::Fs(event));
        })
        .map_err(io::Error::other)?;
        thread::Builder::new()
            .name("gamevault-achievement-watcher".into())
            .spawn(move || run(app, database, watcher, events))?;
        Ok(Self(sender))
    }

    pub fn refresh(&self) {
        let _ = self.0.send(Message::Refresh);
    }
}

fn roots(database: &Database) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(roaming) = env::var_os("APPDATA").filter(|directory| !directory.is_empty()) {
        let roaming = PathBuf::from(roaming);
        roots.extend(
            ["GSE Saves", "Goldberg SteamEmu Saves", "Steam/CODEX"]
                .map(|subdir| roaming.join(subdir)),
        );
    }
    let public = env::var_os("PUBLIC")
        .filter(|directory| !directory.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\Users\Public"), PathBuf::from);
    roots
        .extend(["RUNE", "CODEX", "EMPRESS"].map(|name| public.join("Documents/Steam").join(name)));
    if let Ok(settings) = database.integration_settings() {
        roots.extend(
            settings
                .custom_emulator_paths
                .into_iter()
                .map(PathBuf::from)
                .filter(|path| path.is_absolute()),
        );
    }
    roots.sort();
    roots.dedup();
    roots
}

fn run(
    app: AppHandle,
    database: Database,
    mut watcher: RecommendedWatcher,
    events: mpsc::Receiver<Message>,
) {
    let mut watched = HashMap::new();
    let mut targets = roots(&database);
    let mut available = configure(&mut watcher, &mut watched, &targets);
    replay(&app, &database, &available, false);
    let mut pending = HashMap::<PathBuf, (Instant, u8)>::new();
    loop {
        let message = if let Some(deadline) = pending.values().map(|(deadline, _)| *deadline).min()
        {
            events.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        } else {
            events
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        match message {
            Ok(Message::Refresh) => {
                targets = roots(&database);
                available = configure(&mut watcher, &mut watched, &targets);
                replay(&app, &database, &available, false);
            }
            Ok(Message::Fs(Ok(event))) => {
                if event.need_rescan() {
                    available = configure(&mut watcher, &mut watched, &targets);
                    replay(&app, &database, &available, true);
                }
                if matches!(
                    event.kind,
                    EventKind::Create(_)
                        | EventKind::Remove(_)
                        | EventKind::Modify(ModifyKind::Name(_))
                ) && event
                    .paths
                    .iter()
                    .any(|path| targets.iter().any(|root| root.starts_with(path)))
                {
                    let current = configure(&mut watcher, &mut watched, &targets);
                    let added = current.difference(&available).cloned().collect();
                    replay(&app, &database, &added, true);
                    available = current;
                }
                if matches!(
                    event.kind,
                    EventKind::Create(_) | EventKind::Modify(_) | EventKind::Any
                ) {
                    for path in event.paths {
                        if locate_file(&targets, &path).is_some() {
                            pending.insert(path, (Instant::now() + DEBOUNCE, 0));
                        }
                    }
                }
            }
            Ok(Message::Fs(Err(error))) => eprintln!("GameVault achievement watcher: {error}"),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let now = Instant::now();
        let due: Vec<_> = pending
            .iter()
            .filter(|(_, (deadline, _))| *deadline <= now)
            .map(|(path, (_, retry))| (path.clone(), *retry))
            .collect();
        for (path, retry) in due {
            pending.remove(&path);
            if let Some(app_id) = locate_file(&targets, &path) {
                if process_file(&app, &database, &path, app_id, true).is_err()
                    && retry < 2
                    && path.is_file()
                {
                    pending.insert(path, (now + DEBOUNCE, retry + 1));
                }
            }
        }
    }
}

fn configure(
    watcher: &mut RecommendedWatcher,
    watched: &mut HashMap<PathBuf, RecursiveMode>,
    roots: &[PathBuf],
) -> HashSet<PathBuf> {
    let mut desired = HashMap::new();
    let mut available = HashSet::new();
    for root in roots {
        if root.is_dir() {
            available.insert(root.clone());
            desired.insert(root.clone(), RecursiveMode::Recursive);
        }
        if let Some(parent) = root.ancestors().skip(1).find(|parent| parent.is_dir()) {
            // Watch the nearest existing parent so a newly created save root is picked up.
            desired
                .entry(parent.to_owned())
                .or_insert(RecursiveMode::NonRecursive);
        }
    }
    watched.retain(|path, &mut mode| {
        if desired.get(path) == Some(&mode) {
            return true;
        }
        let _ = watcher.unwatch(path);
        false
    });
    for (path, mode) in desired {
        if let std::collections::hash_map::Entry::Vacant(slot) = watched.entry(path) {
            match watcher.watch(slot.key(), mode) {
                Ok(()) => {
                    slot.insert(mode);
                }
                Err(error) => {
                    eprintln!("GameVault could not watch an achievement directory: {error}")
                }
            }
        }
    }
    available
}

fn replay(app: &AppHandle, database: &Database, roots: &HashSet<PathBuf>, notify: bool) {
    for root in roots {
        let targets = std::slice::from_ref(root);
        for entry in WalkDir::new(root)
            .max_depth(5)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() != 1 || entry.file_name().to_string_lossy().parse::<u32>().is_ok()
            })
            .filter_map(Result::ok)
        {
            if entry.file_type().is_file() {
                if let Some(app_id) = locate_file(targets, entry.path()) {
                    let _ = process_file(app, database, entry.path(), app_id, notify);
                }
            }
        }
    }
}

fn locate_file(roots: &[PathBuf], file: &Path) -> Option<u32> {
    let name = file.file_name()?.to_str()?;
    if !name.eq_ignore_ascii_case("achievements.json")
        && !name.eq_ignore_ascii_case("achievements.ini")
    {
        return None;
    }
    roots.iter().find_map(|root| {
        let id = file
            .strip_prefix(root)
            .ok()?
            .components()
            .next()?
            .as_os_str()
            .to_str()?
            .parse()
            .ok()?;
        (id != 0).then_some(id)
    })
}

fn process_file(
    app: &AppHandle,
    database: &Database,
    file: &Path,
    app_id: u32,
    notify: bool,
) -> Result<(), String> {
    let games = database.achievement_games(app_id)?;
    if games.is_empty() {
        return Ok(());
    }
    let mut bytes = Vec::new();
    fs::File::open(file)
        .and_then(|file| {
            file.take((MAX_FILE_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("Achievement file exceeded the size limit.".into());
    }
    let content = decode_text(&bytes)?;
    let unlocked = if file
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ini"))
    {
        parse_ini(&content)
    } else {
        parse_json(&content)?
    };
    if unlocked.is_empty() {
        return Ok(());
    }
    let entries: Vec<_> = unlocked
        .into_iter()
        .filter(|name| valid_api_name(name))
        .map(|name| unlocked_entry(name, "local_emu"))
        .collect();
    for game_id in games {
        let unlocks = database.write_achievements(game_id, app_id, &entries, None)?;
        if !unlocks.is_empty() {
            publish(
                app,
                Some(game_id),
                unlocks,
                notify && playing_since(app, Some(game_id)).is_some(),
            );
        }
    }
    Ok(())
}

fn decode_text(bytes: &[u8]) -> Result<String, String> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Some(data) = bytes
        .strip_prefix(b"\xff\xfe")
        .or_else(|| bytes.strip_prefix(b"\xfe\xff"))
    {
        let little = bytes[0] == 0xff;
        if data.len() % 2 != 0 {
            return Err("Invalid UTF-16 achievement file.".into());
        }
        let chars: Vec<_> = data
            .chunks_exact(2)
            .map(|pair| {
                let pair = [pair[0], pair[1]];
                if little {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        String::from_utf16(&chars).map_err(|error| error.to_string())
    } else {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|error| error.to_string())
    }
}

fn parse_json(content: &str) -> Result<HashSet<String>, String> {
    let value: Value = serde_json::from_str(content).map_err(|error| error.to_string())?;
    let achievements = value.get("achievements").unwrap_or(&value);
    let achieved = |entry: &Value| entry.get("achieved").and_then(Value::as_bool) == Some(true);
    let mut unlocked = HashSet::new();
    if let Some(map) = achievements.as_object() {
        unlocked.extend(
            map.iter()
                .filter(|(_, entry)| achieved(entry))
                .map(|(name, _)| name.clone()),
        );
    } else if let Some(list) = achievements.as_array() {
        unlocked.extend(
            list.iter()
                .filter(|entry| achieved(entry))
                .filter_map(|entry| {
                    entry
                        .get("api_name")
                        .or_else(|| entry.get("name"))
                        .and_then(Value::as_str)
                })
                .map(str::to_owned),
        );
    }
    Ok(unlocked)
}

fn parse_ini(content: &str) -> HashSet<String> {
    let mut section = None;
    let mut unlocked = HashSet::new();
    for line in content.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.split_once(']'))
            .map(|(name, _)| name.trim())
        {
            section = Some(name);
        } else if let (Some(name), Some((key, value))) = (section, line.split_once('=')) {
            if key.trim().eq_ignore_ascii_case("achieved")
                && value
                    .split([';', '#'])
                    .next()
                    .is_some_and(|value| value.trim() == "1")
            {
                unlocked.insert(name.to_owned());
            }
        }
    }
    unlocked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_unlocked_entries() {
        assert_eq!(
            parse_json(r#"{"ACH_ONE":{"achieved":true},"ACH_TWO":{"achieved":false}}"#).unwrap(),
            HashSet::from(["ACH_ONE".into()])
        );
        assert_eq!(
            parse_ini("[ONE]\nAchieved=1 ; saved\n[TWO]\nAchieved=0\n"),
            HashSet::from(["ONE".into()])
        );
    }
}
