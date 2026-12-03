//! Application facade used by both the CLI and the Tauri shell.

use crate::engine::{Backends, Engine, EngineConfig, EngineError, EngineOptions};
use crate::settings::{LaunchBehaviour, Settings, SettingsError, SettingsStore};
use crate::status::EngineStatus;
use std::path::Path;
use std::sync::{Arc, Mutex};
use synq_platform::{Autostart, PlatformError};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error("could not start the audio engine: {0}")]
    Spawn(#[from] std::io::Error),
}

pub struct App {
    engine: Engine,
    store: SettingsStore,
    settings: Mutex<Settings>,
    autostart: Arc<dyn Autostart>,
    warnings: Vec<String>,
}

pub fn engine_config(s: &Settings) -> EngineConfig {
    EngineConfig {
        capture_device: s.audio.capture_device.clone(),
        buffer_ms: s.audio.buffer_ms,
        selected: s.audio.selected_devices.iter().cloned().collect(),
        offsets_ms: s.audio.device_offsets_ms.clone(),
        auto_reconnect: s.audio.auto_reconnect,
    }
}

impl App {
    pub fn new(dir: &Path, backends: Backends, autostart: Arc<dyn Autostart>, opts: EngineOptions) -> Result<Self, AppError> {
        let store = SettingsStore::new(dir);
        let (settings, warn) = store.load();
        let mut warnings: Vec<String> = warn.into_iter().collect();
        for w in &warnings {
            tracing::warn!("{w}");
        }
        let engine = Engine::start(backends, engine_config(&settings), opts)?;

        // Keep the registration reliable: re-register if the setting is on but the entry is stale.
        if settings.general.start_with_windows {
            match autostart.is_enabled() {
                Ok(true) => {}
                Ok(false) => {
                    if let Err(e) = autostart.set_enabled(true) {
                        warnings.push(format!("could not register start with Windows: {e}"));
                    }
                }
                Err(e) => warnings.push(format!("could not check start with Windows: {e}")),
            }
        }

        let app = Self { engine, store, settings: Mutex::new(settings.clone()), autostart, warnings };
        let enable = match settings.general.launch {
            LaunchBehaviour::AlwaysEnableSync => true,
            LaunchBehaviour::ResumeLastState => settings.audio.last_sync_enabled,
            LaunchBehaviour::NeverEnableSync => false,
        };
        if enable {
            if let Err(e) = app.engine.set_enabled(true) {
                tracing::warn!("could not enable synchronisation at launch: {e}");
            }
        }
        Ok(app)
    }

    #[cfg(feature = "system-backends")]
    pub fn with_system_backends(dir: &Path) -> Result<Self, AppError> {
        let backends = Backends::system();
        let autostart = Arc::new(synq_platform::SystemAutostart::for_current_exe()?);
        Self::new(dir, backends, autostart, EngineOptions::default())
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn status(&self) -> EngineStatus {
        self.engine.status()
    }
    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    pub fn autostart_enabled(&self) -> Result<bool, PlatformError> {
        self.autostart.is_enabled()
    }
    pub fn refresh(&self) -> Result<(), AppError> {
        Ok(self.engine.refresh()?)
    }

    fn persist(&self, s: &Settings) {
        if let Err(e) = self.store.save(s) {
            tracing::error!("could not save settings: {e}");
        }
    }

    pub fn set_sync(&self, on: bool) -> Result<(), AppError> {
        self.engine.set_enabled(on)?;
        let mut s = self.settings.lock().unwrap_or_else(|p| p.into_inner());
        s.audio.last_sync_enabled = on;
        self.persist(&s);
        Ok(())
    }

    pub fn set_device_selected(&self, id: &str, selected: bool) -> Result<(), AppError> {
        let mut next = self.settings();
        next.audio.selected_devices.retain(|d| d != id);
        if selected {
            next.audio.selected_devices.push(id.to_string());
        }
        self.apply(next)
    }

    /// Validate, apply to the engine and autostart, then persist. Nothing is
    /// saved if the engine refuses the configuration or autostart fails.
    pub fn update_settings(&self, next: Settings) -> Result<(), AppError> {
        next.validate()?;
        self.apply(next)
    }

    fn apply(&self, next: Settings) -> Result<(), AppError> {
        next.validate()?;
        let current = self.settings();
        self.engine.configure(engine_config(&next))?;
        if next.general.start_with_windows != current.general.start_with_windows {
            if let Err(e) = self.autostart.set_enabled(next.general.start_with_windows) {
                // roll the engine back so state stays consistent
                let _ = self.engine.configure(engine_config(&current));
                return Err(e.into());
            }
        }
        self.persist(&next);
        *self.settings.lock().unwrap_or_else(|p| p.into_inner()) = next;
        Ok(())
    }

    pub fn shutdown(&self) {
        self.engine.shutdown();
    }
}
