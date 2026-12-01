use crate::{
    commands::query,
    db::{Database, ThemeSettings, Unlock},
    AppLifecycle,
};
use serde::Serialize;
use std::{
    sync::{atomic::Ordering, Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::{mpsc, oneshot};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

const LABEL: &str = "toast";

#[derive(Clone, Serialize)]
pub(crate) struct Toast {
    serial: u32,
    theme: ThemeSettings,
    localize_title: bool,
    #[serde(flatten)]
    unlock: Unlock,
}

struct CurrentToast {
    toast: Toast,
    ready: Option<oneshot::Sender<()>>,
}

struct QueuedToast {
    unlock: Unlock,
    preview_theme: Option<ThemeSettings>,
    is_preview: bool,
}

pub(crate) struct Overlay {
    queue: mpsc::UnboundedSender<QueuedToast>,
    current: Mutex<Option<CurrentToast>>,
}

impl Overlay {
    pub fn start(app: AppHandle) -> Arc<Self> {
        let (queue, receiver) = mpsc::unbounded_channel();
        let overlay = Arc::new(Self {
            queue,
            current: Mutex::new(None),
        });
        tauri::async_runtime::spawn(run(app, overlay.clone(), receiver));
        overlay
    }

    pub fn enqueue(&self, unlock: Unlock) {
        let _ = self.queue.send(QueuedToast {
            unlock,
            preview_theme: None,
            is_preview: false,
        });
    }

    pub fn preview(&self, theme: Option<ThemeSettings>) -> Result<(), String> {
        let unlock = Unlock {
            game_id: None,
            game_title: "GameVault".into(),
            title: "Overlay Preview".into(),
            icon_path: None,
            is_milestone: false,
        };
        self.queue
            .send(QueuedToast {
                unlock,
                preview_theme: theme,
                is_preview: true,
            })
            .map_err(|_| "The achievement overlay is unavailable.".into())
    }
}

async fn run(
    app: AppHandle,
    overlay: Arc<Overlay>,
    mut receiver: mpsc::UnboundedReceiver<QueuedToast>,
) {
    let mut serial = 0u32;
    while let Some(QueuedToast {
        unlock,
        preview_theme,
        is_preview,
    }) = receiver.recv().await
    {
        if app
            .state::<AppLifecycle>()
            .allow_exit
            .load(Ordering::Acquire)
        {
            continue;
        }
        if !is_preview {
            let _ = app.emit("achievement-unlocked", &unlock);
        }
        let theme = match preview_theme {
            Some(theme) => theme,
            None => {
                let database = app.state::<Database>().inner().clone();
                query(move || database.theme_preferences())
                    .await
                    .unwrap_or_default()
            }
        };
        serial = serial.wrapping_add(1);
        let (ready, render) = oneshot::channel();
        let toast = Toast {
            serial,
            localize_title: is_preview || unlock.is_milestone,
            unlock,
            theme,
        };
        *overlay.current.lock().expect("toast lock") = Some(CurrentToast {
            toast,
            ready: Some(ready),
        });
        let handle = app.clone();
        let window = tauri::async_runtime::spawn_blocking(move || build_window(&handle)).await;
        match window {
            Ok(Ok(window)) => {
                if matches!(
                    tokio::time::timeout(Duration::from_secs(8), render).await,
                    Ok(Ok(()))
                ) {
                    if let Err(error) = show_without_activation(&window) {
                        eprintln!("GameVault toast could not be shown: {error}");
                    } else {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
                let _ = window.destroy();
                for _ in 0..50 {
                    if app.get_webview_window(LABEL).is_none() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
            Ok(Err(error)) => eprintln!("GameVault toast could not be created: {error}"),
            Err(error) => eprintln!("GameVault toast task: {error}"),
        }
        *overlay.current.lock().expect("toast lock") = None;
    }
}

fn build_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == LABEL)
        .expect("GameVault has a toast window configuration");
    let window = WebviewWindowBuilder::from_config(app, config)?.build()?;
    if let Err(error) = window.set_ignore_cursor_events(true) {
        let _ = window.destroy();
        return Err(error);
    }
    Ok(window)
}

fn show_without_activation(
    window: &WebviewWindow,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let hwnd = window.hwnd()?;
    let monitor = window
        .primary_monitor()?
        .ok_or("Primary monitor is unavailable.")?;
    let work = monitor.work_area();
    let size = window.outer_size()?;
    let gap = (18.0 * monitor.scale_factor()).round() as i32;
    let x = work.position.x + work.size.width.saturating_sub(size.width) as i32 - gap;
    let y = work.position.y + work.size.height.saturating_sub(size.height) as i32 - gap;
    let required = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT).0 as isize;
    // The WebView is built hidden. Show it through Win32 without activating the window.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | required);
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & required != required {
            return Err("Windows did not apply the non-activating overlay styles.".into());
        }
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn get_toast(window: WebviewWindow, overlay: State<'_, Arc<Overlay>>) -> Option<Toast> {
    if window.label() != LABEL {
        return None;
    }
    overlay
        .current
        .lock()
        .ok()?
        .as_ref()
        .map(|current| current.toast.clone())
}

#[tauri::command]
pub(crate) fn toast_ready(window: WebviewWindow, overlay: State<'_, Arc<Overlay>>, serial: u32) {
    if window.label() == LABEL {
        if let Ok(mut slot) = overlay.current.lock() {
            if let Some(current) = slot
                .as_mut()
                .filter(|current| current.toast.serial == serial)
            {
                if let Some(ready) = current.ready.take() {
                    let _ = ready.send(());
                }
            }
        }
    }
}
