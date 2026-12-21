use crate::{
    achievements::{self, AchievementEngine},
    autostart,
    db::{
        Achievement, Database, Game, GameSession, IntegrationSettings, LibraryStats, ThemeSettings,
    },
    metadata::{
        exact_catalog_match, exact_match, steam_id, Candidate, CatalogCandidate, MetadataService,
    },
    overlay::Overlay,
    steam::{self, SteamGame},
    tracker::{Tracker, TrackingStatus},
};
use std::sync::Arc;
use std::{os::windows::ffi::OsStrExt, path::Path, process::Command};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::ERROR_ELEVATION_REQUIRED,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

pub(crate) async fn query<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn add_game(
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    title: String,
    exe_path: String,
    status: String,
    steam_app_id: Option<i64>,
) -> Result<i64, String> {
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let engine = engine.inner().clone();
    let lookup_title = title.clone();
    let app_id = steam_app_id.map(steam_id).transpose()?;
    let writer = database.clone();
    let game_id = query(move || writer.add_game(&title, &exe_path, &status, app_id)).await?;
    on_game_added(&app, &database, game_id, app_id.is_some()).await;
    tauri::async_runtime::spawn(async move {
        if let Err(error) = enrich_game(
            &app,
            database.clone(),
            &metadata,
            game_id,
            &lookup_title,
            app_id,
        )
        .await
        {
            eprintln!("GameVault metadata: {error}");
        }
        if let Err(error) = engine
            .sync(&app, database, &metadata, game_id, None, true)
            .await
        {
            eprintln!("GameVault achievements: {error}");
        }
    });
    Ok(game_id)
}

async fn on_game_added(app: &AppHandle, database: &Database, game_id: i64, steam_linked: bool) {
    let rules = database.clone();
    match query(move || {
        rules.game_milestones(game_id, 0)?;
        rules.library_milestones(false)
    })
    .await
    {
        Ok((_, unlocks)) if !unlocks.is_empty() => {
            achievements::publish(
                app,
                None,
                unlocks,
                achievements::playing_since(app, None).is_some(),
            );
        }
        Ok(_) => {}
        Err(error) => eprintln!("GameVault milestones: {error}"),
    }
    if steam_linked {
        app.state::<Arc<AchievementEngine>>().watcher.refresh();
    }
    let _ = app.emit("library-stats-changed", ());
}

#[tauri::command]
pub(crate) async fn scan_roms(
    window: WebviewWindow,
    emulator: crate::roms::Emulator,
    executable: String,
    folder: String,
) -> Result<Vec<(String, String)>, String> {
    library_only(&window)?;
    query(move || {
        Ok(
            crate::roms::scan(emulator, Path::new(&executable), Path::new(&folder))?
                .into_iter()
                .filter_map(|rom| Some((rom.title, rom.args.last()?.clone())))
                .collect(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn import_roms(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    emulator: crate::roms::Emulator,
    executable: String,
    folder: String,
    selected: Option<std::collections::HashSet<String>>,
) -> Result<usize, String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let engine = engine.inner().clone();
    let writer = database.clone();
    let imported = query(move || {
        let roms = crate::roms::scan(emulator, Path::new(&executable), Path::new(&folder))?;
        let mut added = Vec::new();
        for rom in roms {
            if selected
                .as_ref()
                .is_some_and(|paths| !rom.args.last().is_some_and(|p| paths.contains(p)))
            {
                continue;
            }
            if let Some(id) = writer.add_rom(&rom.title, &executable, &rom.args)? {
                added.push((id, rom.title));
                if let Err(error) = writer.game_milestones(id, 0) {
                    eprintln!("GameVault ROM milestones: {error}");
                }
            }
        }
        Ok(added)
    })
    .await?;
    let count = imported.len();
    if let Some((id, _)) = imported.last() {
        on_game_added(&app, &database, *id, false).await;
        tauri::async_runtime::spawn(async move {
            for (id, title) in imported {
                if let Err(error) =
                    enrich_game(&app, database.clone(), &metadata, id, &title, None).await
                {
                    eprintln!("GameVault ROM metadata: {error}");
                }
                if let Err(error) = engine
                    .sync(&app, database.clone(), &metadata, id, None, true)
                    .await
                {
                    eprintln!("GameVault ROM achievements: {error}");
                }
            }
        });
    }
    Ok(count)
}

#[tauri::command]
pub(crate) async fn add_backlog_game(
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    title: String,
    steam_app_id: i64,
) -> Result<i64, String> {
    let app_id = steam_id(steam_app_id)?;
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let engine = engine.inner().clone();
    let writer = database.clone();
    let lookup_title = title.clone();
    let game_id = query(move || writer.add_backlog_game(&title, app_id)).await?;
    on_game_added(&app, &database, game_id, true).await;
    tauri::async_runtime::spawn(async move {
        if let Err(error) = enrich_game(
            &app,
            database.clone(),
            &metadata,
            game_id,
            &lookup_title,
            Some(app_id),
        )
        .await
        {
            eprintln!("GameVault Steam metadata: {error}");
        }
        if let Err(error) = engine
            .sync(&app, database, &metadata, game_id, None, true)
            .await
        {
            eprintln!("GameVault Steam achievements: {error}");
        }
    });
    Ok(game_id)
}

#[tauri::command]
pub(crate) async fn add_catalog_backlog_game(
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    candidate: CatalogCandidate,
) -> Result<i64, String> {
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let engine = engine.inner().clone();
    let steam_linked = candidate.steam_app_id.is_some();
    let writer = database.clone();
    let initial = candidate.clone();
    let game_id = query(move || writer.add_catalog_backlog_entry(&initial)).await?;
    on_game_added(&app, &database, game_id, steam_linked).await;
    tauri::async_runtime::spawn(async move {
        let key_reader = database.clone();
        let rawg_key = query(move || key_reader.rawg_api_key())
            .await
            .ok()
            .flatten();
        match metadata
            .resolve_catalog_metadata(&candidate, rawg_key.as_deref())
            .await
        {
            Ok(details) => {
                let _update = metadata.lock_game(game_id).await;
                let saver = database.clone();
                if query(move || saver.apply_metadata(game_id, &details, true))
                    .await
                    .unwrap_or(false)
                {
                    let _ = app.emit("game-metadata-updated", game_id);
                    app.state::<Arc<AchievementEngine>>().watcher.refresh();
                }
            }
            Err(error) => eprintln!("GameVault catalog metadata: {error}"),
        }
        if let Err(error) = engine
            .sync(&app, database, &metadata, game_id, None, true)
            .await
        {
            eprintln!("GameVault achievements: {error}");
        }
    });
    Ok(game_id)
}

#[tauri::command]
pub(crate) async fn add_manual_backlog_game(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    title: String,
    cover_source: Option<String>,
) -> Result<i64, String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let engine = engine.inner().clone();
    let checker = database.clone();
    let checked_title = title.clone();
    query(move || checker.can_insert_backlog_game(&checked_title, None)).await?;
    let (cover_path, cover_url) = match cover_source {
        Some(source) if !source.trim().is_empty() => metadata.import_custom_cover(&source).await?,
        _ => (None, None),
    };
    let writer = database.clone();
    let game_id = query(move || {
        writer.add_manual_backlog_entry(&title, cover_path.as_deref(), cover_url.as_deref())
    })
    .await?;
    on_game_added(&app, &database, game_id, false).await;
    tauri::async_runtime::spawn(async move {
        if let Err(error) = engine
            .sync(&app, database, &metadata, game_id, None, true)
            .await
        {
            eprintln!("GameVault achievements: {error}");
        }
    });
    Ok(game_id)
}

async fn enrich_game(
    app: &AppHandle,
    database: Database,
    metadata: &Arc<MetadataService>,
    game_id: i64,
    title: &str,
    known_id: Option<u32>,
) -> Result<(), String> {
    let details = match known_id {
        Some(id) => metadata.details(id).await?,
        None => {
            let steam_match = metadata
                .search(title)
                .await
                .ok()
                .and_then(|candidates| exact_match(title, &candidates));
            if let Some(id) = steam_match {
                metadata.details(id).await?
            } else {
                let reader = database.clone();
                let rawg_key = query(move || reader.rawg_api_key()).await.ok().flatten();
                let candidates = metadata
                    .clone()
                    .search_catalog(title, rawg_key.as_deref())
                    .await?;
                let Some(matched) = exact_catalog_match(title, &candidates).cloned() else {
                    return Ok(());
                };
                metadata
                    .resolve_catalog_metadata(&matched, rawg_key.as_deref())
                    .await?
            }
        }
    };
    let _update = metadata.lock_game(game_id).await;
    let expected = known_id.map(i64::from);
    let reader = database.clone();
    let original_title = title.to_owned();
    if !query(move || reader.matches_metadata_target(game_id, expected, &original_title)).await? {
        return Ok(());
    }
    if query(move || database.save_metadata(game_id, &details, expected)).await? {
        let _ = app.emit("game-metadata-updated", game_id);
        app.state::<Arc<AchievementEngine>>().watcher.refresh();
        app.state::<crate::discord::Presence>().refresh();
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn search_games_catalog(
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    query: String,
) -> Result<Vec<CatalogCandidate>, String> {
    let reader = database.inner().clone();
    let rawg_key = self::query(move || reader.rawg_api_key()).await?;
    metadata
        .inner()
        .clone()
        .search_catalog(&query, rawg_key.as_deref())
        .await
}

#[tauri::command]
pub(crate) async fn search_metadata(
    metadata: State<'_, Arc<MetadataService>>,
    query: String,
) -> Result<Vec<Candidate>, String> {
    metadata.search(&query).await
}

#[tauri::command]
pub(crate) async fn get_backlog_release_years(
    metadata: State<'_, Arc<MetadataService>>,
    app_ids: Vec<u32>,
) -> Result<std::collections::HashMap<u32, u16>, String> {
    Ok(metadata.inner().clone().release_years(app_ids).await)
}

#[tauri::command]
pub(crate) async fn link_game_executable(
    database: State<'_, Database>,
    game_id: i64,
    exe_path: String,
) -> Result<(), String> {
    let database = database.inner().clone();
    query(move || database.link_game_executable(game_id, &exe_path)).await
}

#[tauri::command]
pub(crate) async fn apply_game_metadata(
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    game_id: i64,
    steam_app_id: i64,
) -> Result<(), String> {
    let app_id = steam_id(steam_app_id)?;
    let _update = metadata.lock_game(game_id).await;
    let database = database.inner().clone();
    let reader = database.clone();
    let expected = query(move || reader.game_app_id(game_id)).await?;
    let details = metadata.details(app_id).await?;
    if !query(move || database.save_metadata(game_id, &details, expected)).await? {
        return Err("This game is no longer in your library.".into());
    }
    let _ = app.emit("game-metadata-updated", game_id);
    app.state::<Arc<AchievementEngine>>().watcher.refresh();
    Ok(())
}

#[tauri::command]
pub(crate) async fn apply_catalog_metadata(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    game_id: i64,
    candidate: CatalogCandidate,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let engine = engine.inner().clone();
    let key_reader = database.clone();
    let rawg_key = query(move || key_reader.rawg_api_key()).await?;
    let mut details = metadata
        .resolve_catalog_metadata(&candidate, rawg_key.as_deref())
        .await?;
    apply_local_banner_if_needed(&database, &metadata, game_id, &mut details).await;
    let _update = metadata.lock_game(game_id).await;
    let saver = database.clone();
    if !query(move || saver.apply_metadata(game_id, &details, false)).await? {
        return Err("This game is no longer in your library.".into());
    }
    drop(_update);
    let _ = app.emit("game-metadata-updated", game_id);
    let _ = app.emit("library-stats-changed", ());
    engine.watcher.refresh();
    app.state::<crate::discord::Presence>().refresh();
    let sync_app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = engine
            .sync(&sync_app, database, &metadata, game_id, None, true)
            .await
        {
            eprintln!("GameVault achievements: {error}");
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn apply_manual_metadata(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    game_id: i64,
    title: String,
    cover_source: Option<String>,
) -> Result<(), String> {
    library_only(&window)?;
    if title.trim().is_empty() {
        return Err("Enter a game title.".into());
    }
    let (cover_path, cover_url) = match cover_source {
        Some(source) if !source.trim().is_empty() => metadata.import_custom_cover(&source).await?,
        _ => (None, None),
    };
    let _update = metadata.lock_game(game_id).await;
    let database = database.inner().clone();
    query(move || {
        database.apply_manual_metadata(game_id, &title, cover_path.as_deref(), cover_url.as_deref())
    })
    .await?;
    let _ = app.emit("game-metadata-updated", game_id);
    let _ = app.emit("library-stats-changed", ());
    app.state::<crate::discord::Presence>().refresh();
    Ok(())
}

#[tauri::command]
pub(crate) async fn refresh_game_metadata(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    engine: State<'_, Arc<AchievementEngine>>,
    game_id: i64,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let metadata = metadata.inner().clone();
    let reader = database.clone();
    let ((title, app_id, source, source_id), rawg_key) =
        query(move || Ok((reader.game_refresh_target(game_id)?, reader.rawg_api_key()?))).await?;
    let mut details = if let Some(id) = app_id {
        metadata.details(steam_id(id)?).await?
    } else {
        let candidates = metadata
            .clone()
            .search_catalog(&title, rawg_key.as_deref())
            .await?;
        let chosen = source
            .as_deref()
            .and_then(|src| {
                candidates.iter().find(|c| {
                    c.source.as_str() == src
                        && source_id
                            .as_deref()
                            .is_none_or(|sid| sid.is_empty() || c.source_id == sid)
                })
            })
            .or_else(|| exact_catalog_match(&title, &candidates))
            .or_else(|| candidates.first())
            .cloned()
            .ok_or_else(|| "No games found.".to_owned())?;
        metadata
            .resolve_catalog_metadata(&chosen, rawg_key.as_deref())
            .await?
    };
    apply_local_banner_if_needed(&database, &metadata, game_id, &mut details).await;
    let _update = metadata.lock_game(game_id).await;
    let saver = database.clone();
    if !query(move || saver.apply_metadata(game_id, &details, true)).await? {
        return Err("This game is no longer in your library.".into());
    }
    drop(_update);
    let _ = app.emit("game-metadata-updated", game_id);
    let _ = app.emit("library-stats-changed", ());
    let engine = engine.inner().clone();
    engine.watcher.refresh();
    app.state::<crate::discord::Presence>().refresh();
    let sync_app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = engine
            .sync(&sync_app, database, &metadata, game_id, None, true)
            .await
        {
            eprintln!("GameVault achievements: {error}");
        }
    });
    Ok(())
}

async fn apply_local_banner_if_needed(
    database: &Database,
    metadata: &Arc<MetadataService>,
    game_id: i64,
    details: &mut crate::metadata::GameMetadata,
) {
    if details.banner_path.is_some() && details.metadata_source.as_deref() != Some("Wiki") {
        return;
    }
    let reader = database.clone();
    let Ok((_, _, _, _, exe_path, launch_args)) =
        query(move || reader.game_achievement_context(game_id)).await
    else {
        return;
    };
    let metadata_clone = metadata.clone();
    if let Ok(Some(cached)) = query(move || {
        let Some(splash) = crate::achievements::larp::find_local_banner_image(
            exe_path.as_deref(),
            launch_args.as_deref(),
        ) else {
            return Ok(None);
        };
        Ok(metadata_clone.cache_local_banner(game_id, &splash))
    })
    .await
    {
        details.banner_path = Some(cached);
    }
}

#[tauri::command]
pub(crate) async fn update_game_status(
    database: State<'_, Database>,
    game_id: i64,
    status: String,
) -> Result<(), String> {
    let database = database.inner().clone();
    query(move || database.update_game_status(game_id, &status)).await
}

#[tauri::command]
pub(crate) async fn scan_steam_library(
    database: State<'_, Database>,
) -> Result<Vec<SteamGame>, String> {
    let database = database.inner().clone();
    query(move || steam::scan(&database)).await
}

#[tauri::command]
pub(crate) async fn get_games(database: State<'_, Database>) -> Result<Vec<Game>, String> {
    let database = database.inner().clone();
    query(move || database.games()).await
}

#[tauri::command]
pub(crate) async fn launch_game(
    window: WebviewWindow,
    app: AppHandle,
    game_id: i64,
    database: State<'_, Database>,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || {
        let (configured_path, launch_args) = database.launch_configuration(game_id)?;
        let configured_path = configured_path
            .filter(|path| !path.is_empty())
            .ok_or("Link an executable before launching this game.")?;
        let executable = Path::new(&configured_path);
        if !executable.is_absolute()
            || !executable
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            || !executable.is_file()
        {
            return Err(
                "The game executable could not be found. Update its path in Edit Game.".into(),
            );
        }
        let directory = executable
            .parent()
            .ok_or("The game path has no parent folder.")?;
        let mut command = Command::new(executable);
        command.current_dir(directory);
        if let Some(args) = &launch_args {
            let args: Vec<String> = serde_json::from_str(args)
                .map_err(|_| "The saved ROM launch arguments are invalid.")?;
            if !args.last().is_some_and(|path| Path::new(path).is_file()) {
                return Err("The ROM file could not be found.".into());
            }
            command.args(args);
        }
        match command.spawn() {
            Ok(child) => {
                if launch_args.is_some() {
                    app.state::<Tracker>().register_rom(game_id, child);
                }
                Ok(())
            }
            Err(error)
                if launch_args.is_none()
                    && error.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED.0 as i32) =>
            {
                launch_elevated(executable, directory)
            }
            Err(error) => Err(format!("Could not launch the game: {error}")),
        }
    })
    .await
}

fn launch_elevated(executable: &Path, directory: &Path) -> Result<(), String> {
    let file: Vec<u16> = executable.as_os_str().encode_wide().chain([0]).collect();
    let folder: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR(folder.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "Windows could not launch the game as administrator (code {code})."
        ))
    }
}

#[tauri::command]
pub(crate) async fn relocate_file(
    window: WebviewWindow,
    database: State<'_, Database>,
    game_id: i64,
    file: String,
    rom: bool,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || database.relocate_file(game_id, &file, rom)).await
}

#[tauri::command]
pub(crate) async fn change_session(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    game_id: i64,
    session_id: i64,
    seconds: Option<i64>,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || database.change_session(game_id, session_id, seconds)).await?;
    let _ = app.emit("library-stats-changed", ());
    Ok(())
}

#[tauri::command]
pub(crate) async fn bulk_status(
    window: WebviewWindow,
    database: State<'_, Database>,
    ids: Vec<i64>,
    status: String,
) -> Result<(), String> {
    library_only(&window)?;
    let db = database.inner().clone();
    query(move || db.bulk_status(&ids, &status)).await
}
#[tauri::command]
pub(crate) async fn prioritize(
    window: WebviewWindow,
    database: State<'_, Database>,
    id: i64,
    position: Option<usize>,
) -> Result<(), String> {
    library_only(&window)?;
    let db = database.inner().clone();
    query(move || db.prioritize(id, position)).await
}
#[tauri::command]
pub(crate) async fn merge_entries(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    keep: i64,
    remove: i64,
    other_cover: bool,
) -> Result<(), String> {
    library_only(&window)?;
    if app
        .state::<Tracker>()
        .status()?
        .is_some_and(|s| s.game_id == keep || s.game_id == remove)
    {
        return Err("Close both games before merging.".into());
    }
    let db = database.inner().clone();
    query(move || db.merge_entries(keep, remove, other_cover)).await?;
    let _ = app.emit("achievements-changed", Some(keep));
    let _ = app.emit("library-stats-changed", ());
    Ok(())
}
#[tauri::command]
pub(crate) async fn import_steam_history(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    id: i64,
) -> Result<(), String> {
    library_only(&window)?;
    let db = database.inner().clone();
    let app_id = db.game_app_id(id)?.ok_or("Select a Steam game.")?;
    let settings = db.integration_settings()?;
    let key = settings
        .steam_api_key
        .ok_or("Set a Steam Web API key in Settings to use Steam sync.")?;
    if settings.steam_id_64.is_empty() {
        return Err("Enter your SteamID64 in Settings.".into());
    }
    let input=serde_json::json!({"steamid":settings.steam_id_64,"appids_filter":[app_id],"include_played_free_games":true}).to_string();
    let unavailable =
        "Steam playtime is unavailable. Check your SteamID64 and Game Details privacy.";
    let response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| unavailable)?
        .get("https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/")
        .query(&[("key", key), ("input_json", input)])
        .send()
        .await
        .map_err(|_| unavailable)?
        .error_for_status()
        .map_err(|_| unavailable)?;
    let body: serde_json::Value = serde_json::from_slice(
        &crate::metadata::read_body(response, 1024 * 1024)
            .await
            .map_err(|_| unavailable)?,
    )
    .map_err(|_| unavailable)?;
    let minutes = body["response"]["games"]
        .as_array()
        .and_then(|games| games.iter().find(|g| g["appid"].as_i64() == Some(app_id)))
        .and_then(|g| g["playtime_forever"].as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(unavailable)?;
    app.state::<Tracker>().flush()?;
    db.import_prior(id, app_id, i64::from(minutes) * 60)?;
    let _ = app.emit("library-stats-changed", ());
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_game_sessions(
    database: State<'_, Database>,
    game_id: i64,
) -> Result<Vec<GameSession>, String> {
    let database = database.inner().clone();
    query(move || database.game_sessions(game_id)).await
}

#[tauri::command]
pub(crate) async fn delete_game(
    app: AppHandle,
    database: State<'_, Database>,
    id: i64,
) -> Result<(), String> {
    let database = database.inner().clone();
    query(move || database.delete_game(id)).await?;
    let _ = app.emit("library-stats-changed", ());
    Ok(())
}

#[tauri::command]
pub(crate) fn get_tracking_status(
    tracker: State<'_, Tracker>,
) -> Result<Option<TrackingStatus>, String> {
    tracker.status()
}

#[tauri::command]
pub(crate) async fn get_achievements(
    database: State<'_, Database>,
    game_id: i64,
) -> Result<Vec<Achievement>, String> {
    let database = database.inner().clone();
    query(move || database.achievements(game_id)).await
}

#[tauri::command]
pub(crate) async fn sync_game_achievements(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    engine: State<'_, Arc<AchievementEngine>>,
    metadata: State<'_, Arc<MetadataService>>,
    game_id: i64,
) -> Result<usize, String> {
    library_only(&window)?;
    let since = achievements::playing_since(&app, Some(game_id));
    engine
        .sync(
            &app,
            database.inner().clone(),
            &metadata,
            game_id,
            since,
            false,
        )
        .await
}

#[tauri::command]
pub(crate) async fn set_achievement_unlocked(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    achievement_id: i64,
    unlocked: bool,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let (game_id, toast_unlock) =
        query(move || database.set_achievement_unlocked(achievement_id, unlocked)).await?;
    achievements::publish(
        &app,
        Some(game_id),
        toast_unlock.into_iter().collect(),
        true,
    );
    let _ = app.emit("game-metadata-updated", game_id);
    let _ = app.emit("library-stats-changed", ());
    app.state::<crate::discord::Presence>().refresh();
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_integration_settings(
    window: WebviewWindow,
    database: State<'_, Database>,
) -> Result<IntegrationSettings, String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || database.integration_settings()).await
}

#[tauri::command]
pub(crate) async fn save_integration_settings(
    window: WebviewWindow,
    database: State<'_, Database>,
    engine: State<'_, Arc<AchievementEngine>>,
    mut settings: IntegrationSettings,
) -> Result<(), String> {
    library_only(&window)?;
    let (key, steam_id) =
        steam_credentials(settings.steam_api_key.as_deref(), &settings.steam_id_64)?;
    let (key, steam_id) = (key.map(str::to_owned), steam_id.to_owned());
    let rawg_key = api_key_value(
        settings.rawg_api_key.as_deref(),
        "Enter a valid RAWG API key.",
    )?
    .map(str::to_owned);
    settings.steam_api_key = key;
    settings.rawg_api_key = rawg_key;
    settings.steam_id_64 = steam_id;
    settings.custom_emulator_paths = settings
        .custom_emulator_paths
        .into_iter()
        .map(|path| path.trim().to_owned())
        .filter(|path| !path.is_empty())
        .collect();
    if !achievements::settings_paths_valid(&settings.custom_emulator_paths) {
        return Err("Use full directory paths for emulator saves.".into());
    }
    let database = database.inner().clone();
    query(move || database.save_integration_settings(&settings)).await?;
    engine.watcher.refresh();
    Ok(())
}

fn steam_credentials<'a>(
    key: Option<&'a str>,
    id: &'a str,
) -> Result<(Option<&'a str>, &'a str), String> {
    let id = id.trim();
    if !id.is_empty() && !id.parse::<u64>().is_ok_and(|value| value > 0) {
        return Err("Enter a numeric SteamID64.".into());
    }
    let key = api_key_value(key, "Enter a valid Steam Web API key.")?;
    Ok((key, id))
}

fn api_key_value<'a>(
    key: Option<&'a str>,
    message: &'static str,
) -> Result<Option<&'a str>, String> {
    let key = key.map(str::trim);
    if key.is_some_and(|key| key.len() > 256 || key.chars().any(char::is_control)) {
        return Err(message.into());
    }
    Ok(key)
}

#[tauri::command]
pub(crate) async fn get_onboarding_required(
    window: WebviewWindow,
    database: State<'_, Database>,
) -> Result<bool, String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || database.onboarding_required()).await
}

#[tauri::command]
pub(crate) async fn finish_onboarding(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    theme: ThemeSettings,
    steam_api_key: Option<String>,
    steam_id_64: Option<String>,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let saved = theme.clone();
    query(move || {
        let (key, id) = steam_credentials(
            steam_api_key.as_deref(),
            steam_id_64.as_deref().unwrap_or_default(),
        )?;
        database.finish_onboarding(&saved, key, Some(id))
    })
    .await?;
    if let Err(error) = crate::tray::update_theme(&app, &theme) {
        eprintln!("GameVault tray theme: {error}");
    }
    let _ = app.emit("theme-preferences-changed", &theme);
    Ok(())
}

#[tauri::command]
pub(crate) fn open_steam_api_key_page(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    library_only(&window)?;
    app.opener()
        .open_url("https://steamcommunity.com/dev/apikey", None::<&str>)
        .map_err(|_| "Could not open the Steam API key page.".into())
}

#[tauri::command]
pub(crate) fn open_rawg_api_key_page(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    library_only(&window)?;
    app.opener()
        .open_url("https://rawg.io/apidocs", None::<&str>)
        .map_err(|_| "Could not open the RAWG API page.".into())
}

#[tauri::command]
pub(crate) async fn get_discord_settings(
    database: State<'_, Database>,
) -> Result<crate::discord::DiscordSettings, String> {
    let database = database.inner().clone();
    query(move || database.discord_settings()).await
}

#[tauri::command]
pub(crate) async fn save_discord_settings(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    settings: crate::discord::DiscordSettings,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || database.save_discord_settings(&settings)).await?;
    app.state::<crate::discord::Presence>().refresh();
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_language(database: State<'_, Database>) -> Result<String, String> {
    let database = database.inner().clone();
    query(move || database.language()).await
}

#[tauri::command]
pub(crate) async fn set_language(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    language: String,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let saved = language.clone();
    query(move || database.save_language(&saved)).await?;
    if let Err(error) = crate::tray::update_language(&app, &language) {
        eprintln!("GameVault tray language: {error}");
    }
    let _ = app.emit("language-changed", &language);
    app.state::<crate::discord::Presence>().refresh();
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_theme_preferences(
    database: State<'_, Database>,
) -> Result<ThemeSettings, String> {
    let database = database.inner().clone();
    query(move || database.theme_preferences()).await
}

#[tauri::command]
pub(crate) async fn save_theme_preferences(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    theme: ThemeSettings,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    let saved = theme.clone();
    query(move || database.save_theme_preferences(&saved)).await?;
    if let Err(error) = crate::tray::update_theme(&app, &theme) {
        eprintln!("Could not update the GameVault tray icon: {error}");
    }
    let _ = app.emit("theme-preferences-changed", &theme);
    Ok(())
}

#[tauri::command]
pub(crate) async fn flush_for_update(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    library_only(&window)?;
    query(move || app.state::<Tracker>().flush()).await
}

#[tauri::command]
pub(crate) async fn export_backup(
    window: WebviewWindow,
    database: State<'_, Database>,
    dest_path: String,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || {
        let directory = crate::db::archive::vault_directory().map_err(|error| error.to_string())?;
        crate::db::archive::export(&database, &directory, Path::new(&dest_path))
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn import_backup(
    window: WebviewWindow,
    app: AppHandle,
    zip_path: String,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    library_only(&window)?;
    query(move || {
        let directory = crate::db::archive::vault_directory().map_err(|error| error.to_string())?;
        crate::db::archive::stage(&directory, Path::new(&zip_path))
            .map_err(|error| error.to_string())?;
        if let Err(error) = app.state::<Tracker>().shutdown() {
            crate::db::archive::cancel(&directory);
            return Err(error);
        }
        app.state::<crate::AppLifecycle>()
            .allow_exit
            .store(true, Ordering::Release);
        app.request_restart();
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_gdrive_status(
    window: WebviewWindow,
    database: State<'_, Database>,
    check_remote: Option<bool>,
) -> Result<crate::gdrive::GoogleDriveStatus, String> {
    library_only(&window)?;
    crate::gdrive::get_status(database.inner(), check_remote.unwrap_or(false)).await
}

#[tauri::command]
pub(crate) async fn save_gdrive_config(
    window: WebviewWindow,
    database: State<'_, Database>,
    client_id: String,
    client_secret: Option<String>,
    auto_backup: bool,
) -> Result<crate::gdrive::GoogleDriveStatus, String> {
    library_only(&window)?;
    let db = database.inner().clone();
    query(move || db.save_gdrive_config(&client_id, client_secret.as_deref(), auto_backup)).await?;
    crate::gdrive::get_status(database.inner(), false).await
}

#[tauri::command]
pub(crate) async fn connect_gdrive(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
) -> Result<crate::gdrive::GoogleDriveStatus, String> {
    library_only(&window)?;
    crate::gdrive::connect(&app, database.inner()).await
}

#[tauri::command]
pub(crate) async fn disconnect_gdrive(
    window: WebviewWindow,
    database: State<'_, Database>,
) -> Result<crate::gdrive::GoogleDriveStatus, String> {
    library_only(&window)?;
    let db = database.inner().clone();
    query(move || db.disconnect_gdrive()).await?;
    crate::gdrive::get_status(database.inner(), false).await
}

#[tauri::command]
pub(crate) async fn gdrive_backup_now(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
) -> Result<crate::gdrive::GoogleDriveStatus, String> {
    library_only(&window)?;
    crate::gdrive::backup_now(&app, database.inner()).await
}

#[tauri::command]
pub(crate) async fn gdrive_restore_backup(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
) -> Result<(), String> {
    library_only(&window)?;
    crate::gdrive::restore_backup(&app, database.inner()).await
}

#[tauri::command]
pub(crate) async fn open_gdrive_console_page(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    library_only(&window)?;
    app.opener()
        .open_url(crate::gdrive::CONSOLE_URL, None::<&str>)
        .map_err(|_| "Could not open Google Cloud Console.".into())
}

#[tauri::command]
pub(crate) async fn get_library_stats(
    database: State<'_, Database>,
) -> Result<LibraryStats, String> {
    let database = database.inner().clone();
    query(move || database.library_stats()).await
}

#[tauri::command]
pub(crate) async fn get_autostart_enabled(window: WebviewWindow) -> Result<bool, String> {
    library_only(&window)?;
    query(autostart::enabled).await
}

#[tauri::command]
pub(crate) async fn set_autostart_enabled(
    window: WebviewWindow,
    database: State<'_, Database>,
    enabled: bool,
) -> Result<(), String> {
    library_only(&window)?;
    let database = database.inner().clone();
    query(move || autostart::set_enabled(&database, enabled)).await
}

#[tauri::command]
pub(crate) fn test_achievement_toast(
    window: WebviewWindow,
    overlay: State<'_, Arc<Overlay>>,
    theme: Option<ThemeSettings>,
) -> Result<(), String> {
    library_only(&window)?;
    if let Some(theme) = &theme {
        theme.validate()?;
    }
    overlay.preview(theme)
}

#[tauri::command]
pub(crate) async fn edit_game(
    window: WebviewWindow,
    app: AppHandle,
    database: State<'_, Database>,
    metadata: State<'_, Arc<MetadataService>>,
    game_id: i64,
    title: String,
    exe_path: String,
    total_seconds: Option<i64>,
) -> Result<(), String> {
    library_only(&window)?;
    let _update = metadata.lock_game(game_id).await;
    let database = database.inner().clone();
    let unlocks = query(move || {
        database.edit_game(game_id, &title, &exe_path, total_seconds)?;
        Ok(database
            .game_milestones(game_id, 0)
            .unwrap_or_else(|error| {
                eprintln!("GameVault milestones: {error}");
                Vec::new()
            }))
    })
    .await?;
    let _ = app.emit("library-stats-changed", ());
    if !unlocks.is_empty() {
        achievements::publish(
            &app,
            Some(game_id),
            unlocks,
            achievements::playing_since(&app, Some(game_id)).is_some(),
        );
    }
    Ok(())
}

pub(crate) fn library_only(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Open the GameVault library to use this action.".into())
    }
}
