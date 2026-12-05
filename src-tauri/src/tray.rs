use crate::{
    db::{Database, ThemeSettings},
    tracker::Tracker,
    AppLifecycle,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{atomic::Ordering, OnceLock},
};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WebviewWindowBuilder,
};
use tauri_plugin_dialog::DialogExt;
use windows::Win32::System::{ProcessStatus::K32EmptyWorkingSet, Threading::GetCurrentProcess};

const TRAY_ID: &str = "gamevault";

#[derive(Deserialize)]
struct AccentColors {
    accent_primary: String,
    accent_secondary: String,
}

pub(crate) fn release_window_pages() {
    // Let Windows reclaim cached UI pages after the last WebView closes.
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

struct TrayMenu {
    state: MenuItem<tauri::Wry>,
    pause: MenuItem<tauri::Wry>,
    open: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

fn menu_labels(language: &str) -> (&'static str, &'static str) {
    if language == "pt" {
        ("Abrir biblioteca", "Sair")
    } else {
        ("Open Library", "Quit")
    }
}

fn portuguese(app: &AppHandle) -> bool {
    app.state::<Database>()
        .language()
        .is_ok_and(|language| language == "pt")
}

pub(crate) fn install(app: &AppHandle, theme: &ThemeSettings, language: &str) -> tauri::Result<()> {
    let (open_label, quit_label) = menu_labels(language);
    let open = MenuItem::with_id(app, "open", open_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit_label, true, None::<&str>)?;
    let state = MenuItem::with_id(app, "state", "GameVault", false, None::<&str>)?;
    let pause = MenuItem::with_id(
        app,
        "pause",
        if language == "pt" {
            "Pausar até fechar o jogo"
        } else {
            "Pause until game exits"
        },
        false,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&state, &pause, &open, &quit])?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(themed_icon(app, theme))
        .tooltip("GameVault")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pause" => app.state::<Tracker>().toggle_pause(),
            "open" => request_library(app),
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    ..
                }
            ) {
                refresh_tracking(tray.app_handle());
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                request_library(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(TrayMenu {
        open,
        quit,
        state,
        pause,
    });
    Ok(())
}

pub(crate) fn refresh_tracking(app: &AppHandle) {
    let Some(menu) = app.try_state::<TrayMenu>() else {
        return;
    };
    let status = app
        .try_state::<Tracker>()
        .and_then(|t| t.status().ok().flatten());
    let pt = portuguese(app);
    let label = match &status {
        Some(s) => format!(
            "{} · {} min · {}",
            s.title,
            s.session_seconds / 60,
            match (pt, s.is_paused) {
                (true, true) => "Em pausa",
                (true, false) => "A registar",
                (false, true) => "Paused",
                _ => "Tracking",
            }
        ),
        None if pt => "Nenhum jogo detetado".into(),
        None => "No game detected".into(),
    };
    let paused = status.as_ref().is_some_and(|s| s.manual_pause);
    let _ = menu.state.set_text(label);
    let _ = menu.pause.set_enabled(status.is_some());
    let _ = menu.pause.set_text(match (pt, paused) {
        (true, true) => "Retomar",
        (true, false) => "Pausar até fechar o jogo",
        (false, true) => "Resume",
        _ => "Pause until game exits",
    });
}

pub(crate) fn update_language(app: &AppHandle, language: &str) -> tauri::Result<()> {
    let menu = app.state::<TrayMenu>();
    let (open, quit) = menu_labels(language);
    menu.open.set_text(open)?;
    menu.quit.set_text(quit)
}

pub(crate) fn update_theme(app: &AppHandle, theme: &ThemeSettings) -> tauri::Result<()> {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_icon(Some(themed_icon(app, theme)))?;
    }
    Ok(())
}

fn themed_icon(app: &AppHandle, theme: &ThemeSettings) -> Image<'static> {
    static PRESETS: OnceLock<HashMap<String, AccentColors>> = OnceLock::new();
    let presets = PRESETS.get_or_init(|| {
        serde_json::from_str(include_str!("../../src/theme-presets.json"))
            .expect("GameVault theme palettes are valid")
    });
    let preset = presets.get(&theme.preset).unwrap_or(&presets["obsidian"]);
    let primary = hex_rgb(
        theme
            .accent_primary
            .as_deref()
            .unwrap_or(&preset.accent_primary),
    );
    let secondary = hex_rgb(
        theme
            .accent_secondary
            .as_deref()
            .unwrap_or(&preset.accent_secondary),
    );
    let source = app
        .default_window_icon()
        .expect("GameVault has a bundled icon");
    let mut rgba = source.rgba().to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        tint_pixel(pixel, secondary, primary);
    }
    Image::new_owned(rgba, source.width(), source.height())
}

fn hex_rgb(color: &str) -> [f32; 3] {
    std::array::from_fn(|channel| {
        let start = 1 + channel * 2;
        color
            .get(start..start + 2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .map_or(0.0, f32::from)
    })
}

fn tint_pixel(pixel: &mut [u8], start: [f32; 3], end: [f32; 3]) {
    let [red, green, blue, alpha] = pixel else {
        return;
    };
    if *alpha == 0 {
        return;
    }
    let brightest = f32::from((*red).max(*green).max(*blue));
    let darkest = f32::from((*red).min(*green).min(*blue));
    // Keep the original dark plate and neutral details. The cyan-to-violet
    // artwork gets progressively more tint as its brightness and chroma rise.
    let strength = ((brightest - 65.0) / 135.0).clamp(0.0, 1.0)
        * ((brightest - darkest - 12.0) / 50.0).clamp(0.0, 1.0);
    let position = ((f32::from(*red) - 56.0) / 136.0).clamp(0.0, 1.0);
    for ((channel, start), end) in pixel[..3].iter_mut().zip(start).zip(end) {
        let tint = start + (end - start) * position;
        *channel = (f32::from(*channel) + (tint - f32::from(*channel)) * strength).round() as u8;
    }
}

pub(crate) fn request_library(app: &AppHandle) {
    let lifecycle = app.state::<AppLifecycle>();
    if lifecycle.allow_exit.load(Ordering::Acquire)
        || lifecycle.opening_library.swap(true, Ordering::AcqRel)
    {
        return;
    }

    let handle = app.clone();
    // Let Tauri dispatch WebView creation after the native event handler returns.
    tauri::async_runtime::spawn_blocking(move || {
        let result = open_library(&handle);
        handle
            .state::<AppLifecycle>()
            .opening_library
            .store(false, Ordering::Release);
        if let Err(error) = result {
            handle
                .dialog()
                .message(error.to_string())
                .title(if portuguese(&handle) {
                    "Não foi possível abrir o GameVault"
                } else {
                    "Could not open GameVault"
                })
                .show(|_| {});
        }
    });
}

pub(crate) fn open_library(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .expect("GameVault has a main window configuration");
    // The normal close action destroys this window and its WebView.
    WebviewWindowBuilder::from_config(app, config)?.build()?;
    Ok(())
}

fn quit_app(app: &AppHandle) {
    let lifecycle = app.state::<AppLifecycle>();
    lifecycle.allow_exit.store(true, Ordering::Release);
    if let Err(error) = app.state::<Tracker>().shutdown() {
        lifecycle.allow_exit.store(false, Ordering::Release);
        let (title, message) = if portuguese(app) {
            (
                "Não foi possível sair do GameVault",
                "Não foi possível guardar a sessão atual.",
            )
        } else {
            (
                "Could not quit GameVault",
                "The current session could not be saved.",
            )
        };
        app.dialog()
            .message(format!("{message} {error}"))
            .title(title)
            .show(|_| {});
        return;
    }
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_preserves_background_and_maps_both_ends_of_the_gradient() {
        let start = hex_rgb("#FFC07C");
        let end = hex_rgb("#FF8396");
        for (mut pixel, expected) in [
            ([14, 17, 26, 255], [14, 17, 26, 255]),
            ([56, 189, 248, 0], [56, 189, 248, 0]),
            ([56, 189, 248, 191], [255, 192, 124, 191]),
            ([192, 132, 252, 255], [255, 131, 150, 255]),
        ] {
            tint_pixel(&mut pixel, start, end);
            assert_eq!(pixel, expected);
        }
    }
}
