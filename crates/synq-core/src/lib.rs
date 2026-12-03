//! synq application core. Independent of Tauri and of any UI: the CLI and the
//! desktop app are thin shells over [`App`].

pub mod app;
pub mod engine;
pub mod logging;
pub mod settings;
pub mod status;

pub use app::{App, AppError};
pub use engine::{Backends, Engine, EngineConfig, EngineError, EngineOptions};
pub use settings::{Settings, SettingsError, SettingsStore};
pub use status::EngineStatus;
