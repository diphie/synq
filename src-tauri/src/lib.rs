//! Thin Tauri shell over `synq_core::App`. All audio logic lives in the
//! Tauri-independent crates; this file only does windowing, tray and IPC.
//!
//! **Verification status:** written against the Tauri 2 API but not compiled
//! or run by the author; build it on Windows (see README) and treat the first
//! build as the verification step.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use synq_core::status::EngineStatus;
use synq_core::{App, Settings};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent, Wry};

const ICON_IDLE: &[u8] = include_bytes!("../icons/tray-idle.png");
const ICON_ACTIVE: &[u8] = include_bytes!("../icons/tray-active.png");

/// Gate that lets the status emitter sleep on a condvar (zero wake-ups) while
/// the window is hidden.
struct Pulse {
    visible: Mutex<bool>,
    cv: Condvar,
}
impl Pulse {
    fn set(&self, v: bool) {
        *self.visible.lock().unwrap_or_else(|p| p.into_inner()) = v;
        self.cv.notify_all();
    }
    fn wait_visible(&self) {
        let mut g = self.visible.lock().unwrap_or_else(|p| p.into_inner());
        while !*g {
            g = self.cv.wait(g).unwrap_or_else(|p| p.into_inner());
        }
    }
}

struct TrayParts {
    icon: TrayIcon<Wry>,
    toggle: CheckMenuItem<Wry>,
}

struct Shared {
    app: Arc<App>,
    pulse: Arc<Pulse>,
    tray: Mutex<Option<TrayParts>>,
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    if let Some(s) = app.try_state::<Shared>() {
        s.pulse.set(true);
    }
}

fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    if let Some(s) = app.try_state::<Shared>() {
        s.pulse.set(false);
    }
}

fn quit_app(app: &AppHandle) {
    if let Some(s) = app.try_state::<Shared>() {
        s.app.shutdown(); // the only place audio is stopped on purpose
    }
    app.exit(0);
}

fn refresh_tray(app: &AppHandle) {
    let Some(shared) = app.try_state::<Shared>() else { return };
    let st = shared.app.status();
    let on = st.sync_enabled;
    let running = on && matches!(st.state, synq_core::status::EngineState::Running);
    let tray_guard = shared.tray.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(t) = tray_guard.as_ref() {
        let _ = t.toggle.set_checked(on);
        if let Ok(img) = Image::from_bytes(if running { ICON_ACTIVE } else { ICON_IDLE }) {
            let _ = t.icon.set_icon(Some(img));
        }
        let _ = t.icon.set_tooltip(Some(if running {
            "synq — synchronising"
        } else if on {
            "synq — needs attention"
        } else {
            "synq — sync off"
        }));
    }
}

// ───────────────────────────── IPC ─────────────────────────────

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct About {
    version: String,
    build: String,
    repository: String,
    log_dir: String,
    settings_path: String,
    warnings: Vec<String>,
}

#[tauri::command]
fn get_status(s: State<'_, Shared>) -> EngineStatus {
    s.app.status()
}

#[tauri::command]
fn set_sync(app: AppHandle, s: State<'_, Shared>, enabled: bool) -> Result<(), String> {
    let r = s.app.set_sync(enabled).map_err(|e| e.to_string());
    refresh_tray(&app);
    r
}

#[tauri::command]
fn set_device_selected(s: State<'_, Shared>, id: String, selected: bool) -> Result<(), String> {
    s.app.set_device_selected(&id, selected).map_err(|e| e.to_string())
}

#[tauri::command]
fn refresh_devices(s: State<'_, Shared>) -> Result<(), String> {
    s.app.refresh().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_settings(s: State<'_, Shared>) -> Settings {
    s.app.settings()
}

#[tauri::command]
fn save_settings(s: State<'_, Shared>, settings: Settings) -> Result<(), String> {
    s.app.update_settings(settings).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_about(s: State<'_, Shared>) -> About {
    About {
        version: env!("CARGO_PKG_VERSION").to_string(),
        build: format!(
            "{}-{} {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            if cfg!(debug_assertions) { "debug" } else { "release" }
        ),
        repository: env!("CARGO_PKG_REPOSITORY").to_string(),
        log_dir: synq_platform::log_dir().display().to_string(),
        settings_path: synq_platform::config_dir().join("settings.json").display().to_string(),
        warnings: s.app.warnings().to_vec(),
    }
}

// ───────────────────────────── run ─────────────────────────────

pub fn run() {
    tauri::Builder::default()
        // Must be registered first: a second launch just restores the existing window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            synq_core::logging::init(&synq_platform::log_dir());
            let core = Arc::new(App::with_system_backends(&synq_platform::config_dir()).map_err(|e| e.to_string())?);
            let pulse = Arc::new(Pulse { visible: Mutex::new(false), cv: Condvar::new() });
            app.manage(Shared { app: core.clone(), pulse: pulse.clone(), tray: Mutex::new(None) });

            let open = MenuItem::with_id(app, "open", "Open synq", true, None::<&str>)?;
            let toggle = CheckMenuItem::with_id(app, "toggle", "Audio synchronisation", true, false, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Exit synq", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &toggle, &settings, &quit])?;

            let icon = TrayIconBuilder::with_id("main")
                .icon(Image::from_bytes(ICON_IDLE)?)
                .tooltip("synq")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_main(app),
                    "settings" => {
                        show_main(app);
                        let _ = app.emit("navigate", "settings");
                    }
                    "toggle" => {
                        let shared = app.state::<Shared>();
                        let on = !shared.app.status().sync_enabled;
                        if let Err(e) = shared.app.set_sync(on) {
                            tracing::error!("tray toggle failed: {e}");
                            show_main(app); // make the error visible
                        }
                        refresh_tray(app);
                    }
                    "quit" => quit_app(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            *app.state::<Shared>().tray.lock().unwrap_or_else(|p| p.into_inner()) = Some(TrayParts { icon, toggle });
            refresh_tray(app.handle());

            // Push status to the UI twice a second, but only while the window is visible.
            let handle = app.handle().clone();
            let (emit_core, emit_pulse) = (core.clone(), pulse.clone());
            std::thread::Builder::new().name("synq-ui-emitter".into()).spawn(move || loop {
                emit_pulse.wait_visible();
                let _ = handle.emit("status", &emit_core.status());
                refresh_tray(&handle);
                std::thread::sleep(Duration::from_millis(500));
            })?;

            let background = std::env::args().any(|a| a == synq_platform::BACKGROUND_ARG);
            if !(background || core.settings().general.start_minimised) {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    let to_tray = app.try_state::<Shared>().map_or(true, |s| s.app.settings().general.close_to_tray);
                    if to_tray {
                        api.prevent_close();
                        hide_main(app);
                    } else {
                        quit_app(app);
                    }
                }
                WindowEvent::Resized(_) => {
                    if window.is_minimized().unwrap_or(false) {
                        hide_main(app); // minimise → tray
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![get_status, set_sync, set_device_selected, refresh_devices, get_settings, save_settings, get_about])
        .build(tauri::generate_context!())
        .expect("failed to build the synq application")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(s) = app.try_state::<Shared>() {
                    s.app.shutdown();
                }
            }
        });
}
