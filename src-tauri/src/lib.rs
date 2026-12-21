mod achievements;
mod autostart;
mod commands;
mod db;
mod discord;
mod emulator;
mod gdrive;
mod metadata;
mod overlay;
mod roms;
mod steam;
mod tracker;
mod tray;
mod xbox;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{Manager, RunEvent};
use tauri_plugin_dialog::DialogExt;

struct AppLifecycle {
    allow_exit: AtomicBool,
    opening_library: AtomicBool,
}

pub fn run() {
    let minimized = std::env::args_os()
        .skip(1)
        .any(|argument| argument == "--minimized");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("could not initialize the GameVault async runtime");
    tauri::async_runtime::set(runtime.handle().clone());

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_single_instance::init(|app, arguments, _| {
            if !arguments
                .iter()
                .skip(1)
                .any(|argument| argument == "--minimized")
            {
                tray::request_library(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppLifecycle {
            allow_exit: AtomicBool::new(false),
            opening_library: AtomicBool::new(true),
        })
        .setup(move |app| {
            let (database, artwork, achievement_cache) = db::Database::open()?;
            let directory = db::archive::vault_directory().map_err(std::io::Error::other)?;
            let restore = db::archive::restore(&database, &directory);
            if let Err(error) = &restore {
                db::archive::quarantine(&directory);
                eprintln!("GameVault restore: {error}");
            }
            if let Err(error) = database.onboarding_required() {
                eprintln!("GameVault onboarding: {error}");
            }
            app.asset_protocol_scope().allow_directory(&artwork, true)?;
            app.asset_protocol_scope()
                .allow_directory(&achievement_cache, true)?;
            let night_owl = database
                .initialize_milestones()
                .map_err(std::io::Error::other)?;
            app.manage(Arc::new(metadata::MetadataService::new(artwork)));
            app.manage(overlay::Overlay::start(app.handle().clone()));
            let watcher = emulator::EmulatorWatcher::start(app.handle().clone(), database.clone())?;
            app.manage(Arc::new(achievements::AchievementEngine::new(
                achievement_cache,
                watcher,
            )));
            app.manage(discord::Presence::start(database.clone())?);
            app.manage(tracker::Tracker::start(
                app.handle().clone(),
                database.clone(),
                night_owl,
            )?);
            let theme = database.theme_preferences().unwrap_or_default();
            let language = database.language().unwrap_or_default();
            app.manage(database);
            tray::install(app.handle(), &theme, &language)?;
            if !minimized {
                tray::open_library(app.handle())?;
            }
            let notice = match restore {
                Ok(true) if language == "pt" => Some("Cópia de segurança restaurada."),
                Ok(true) => Some("Backup restored."),
                Err(_) if language == "pt" => Some("Não foi possível concluir o restauro. Consulte a cópia .bak na pasta do GameVault."),
                Err(_) => Some("Restore could not be completed. Check the GameVault folder for the .bak copy."),
                Ok(false) => None,
            };
            if let Some(message) = notice {
                app.dialog().message(message).title("GameVault").show(|_| {});
            }
            app.state::<AppLifecycle>()
                .opening_library
                .store(false, Ordering::Release);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::add_game,
            commands::add_backlog_game,
            commands::add_catalog_backlog_game,
            commands::add_manual_backlog_game,
            commands::scan_roms,
            commands::change_session,
            commands::relocate_file,
            commands::import_roms,
            commands::get_backlog_release_years,
            commands::link_game_executable,
            commands::get_games,
            commands::launch_game,
            commands::get_game_sessions,
            xbox::xbox_history, xbox::import_xbox_title, xbox::open_xbox_key_page,
            commands::bulk_status,commands::prioritize,commands::merge_entries,commands::import_steam_history,
            commands::delete_game,
            commands::get_tracking_status,
            commands::search_games_catalog,
            commands::search_metadata,
            commands::apply_game_metadata,
            commands::apply_catalog_metadata,
            commands::apply_manual_metadata,
            commands::refresh_game_metadata,
            commands::update_game_status,
            commands::scan_steam_library,
            commands::get_achievements,
            commands::sync_game_achievements,
            commands::set_achievement_unlocked,
            commands::get_integration_settings,
            commands::get_onboarding_required,
            commands::finish_onboarding,
            commands::save_integration_settings,
            commands::open_steam_api_key_page,
            commands::open_rawg_api_key_page,
            commands::get_theme_preferences,
            commands::get_language,
            commands::get_discord_settings,
            commands::save_discord_settings,
            commands::set_language,
            commands::save_theme_preferences,
            commands::get_library_stats,
            commands::export_backup,
            commands::flush_for_update,
            commands::import_backup,
            commands::get_gdrive_status,
            commands::save_gdrive_config,
            commands::connect_gdrive,
            commands::disconnect_gdrive,
            commands::gdrive_backup_now,
            commands::gdrive_restore_backup,
            commands::open_gdrive_console_page,
            commands::get_autostart_enabled,
            commands::set_autostart_enabled,
            commands::test_achievement_toast,
            commands::edit_game,
            overlay::get_toast,
            overlay::toast_ready,
        ])
        .build(tauri::generate_context!())
        .expect("could not initialize GameVault")
        .run(|app, event| {
            if let RunEvent::ExitRequested { api, code, .. } = event {
                if !app
                    .state::<AppLifecycle>()
                    .allow_exit
                    .load(Ordering::Acquire)
                {
                    api.prevent_exit();
                    if code.is_none() {
                        tray::release_window_pages();
                    }
                }
            }
        });
}
