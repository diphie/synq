//! Persistent settings: validated, atomically written JSON.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LaunchBehaviour {
    /// Re-enable synchronisation if it was on when synq last exited.
    ResumeLastState,
    AlwaysEnableSync,
    NeverEnableSync,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct General {
    pub start_with_windows: bool,
    pub start_minimised: bool,
    pub close_to_tray: bool,
    pub launch: LaunchBehaviour,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Audio {
    /// Output endpoint whose loopback is captured; `None` = system default output.
    pub capture_device: Option<String>,
    /// Base buffer before latency compensation.
    pub buffer_ms: u32,
    pub selected_devices: Vec<String>,
    /// Manual latency offset per device (positive = delay that device more).
    pub device_offsets_ms: BTreeMap<String, f64>,
    pub auto_reconnect: bool,
    pub last_sync_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    pub general: General,
    pub audio: Audio,
}

impl Default for General {
    fn default() -> Self {
        Self { start_with_windows: false, start_minimised: false, close_to_tray: true, launch: LaunchBehaviour::ResumeLastState }
    }
}
impl Default for Audio {
    fn default() -> Self {
        Self {
            capture_device: None,
            buffer_ms: 60,
            selected_devices: Vec::new(),
            device_offsets_ms: BTreeMap::new(),
            auto_reconnect: true,
            last_sync_enabled: false,
        }
    }
}
impl Default for Settings {
    fn default() -> Self {
        Self { version: SETTINGS_VERSION, general: General::default(), audio: Audio::default() }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("invalid settings: {}", .0.join("; "))]
    Invalid(Vec<String>),
    #[error("could not write settings to {path}: {source}")]
    Write { path: PathBuf, source: std::io::Error },
    #[error("could not serialise settings: {0}")]
    Serialise(#[from] serde_json::Error),
}

impl Settings {
    pub fn validate(&self) -> Result<(), SettingsError> {
        let mut problems = Vec::new();
        if !(20..=500).contains(&self.audio.buffer_ms) {
            problems.push(format!("buffer must be 20–500 ms (got {})", self.audio.buffer_ms));
        }
        for (dev, off) in &self.audio.device_offsets_ms {
            if !off.is_finite() || off.abs() > 1000.0 {
                problems.push(format!("latency offset for '{dev}' must be within ±1000 ms"));
            }
        }
        if let Some(c) = &self.audio.capture_device {
            if self.audio.selected_devices.contains(c) {
                problems.push(format!(
                    "'{c}' is the capture device and cannot also be an output (it would feed back into itself)"
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(SettingsError::Invalid(problems))
        }
    }
}

pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("settings.json") }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load settings. A missing file yields defaults. A corrupt or invalid
    /// file is moved aside to `settings.json.bad` and defaults are used; the
    /// returned string describes what happened so the caller can log it.
    pub fn load(&self) -> (Settings, Option<String>) {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Settings::default(), None),
            Err(e) => return (Settings::default(), Some(format!("could not read {}: {e}", self.path.display()))),
        };
        let parsed = serde_json::from_str::<Settings>(&text)
            .map_err(|e| e.to_string())
            .and_then(|s| s.validate().map(|_| s).map_err(|e| e.to_string()));
        match parsed {
            Ok(s) => (s, None),
            Err(why) => {
                let bad = self.path.with_extension("json.bad");
                let _ = std::fs::rename(&self.path, &bad);
                (Settings::default(), Some(format!("settings were unusable ({why}); moved to {} and reset to defaults", bad.display())))
            }
        }
    }

    pub fn save(&self, s: &Settings) -> Result<(), SettingsError> {
        s.validate()?;
        let w = |source| SettingsError::Write { path: self.path.clone(), source };
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(w)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(s)?).map_err(w)?;
        std::fs::rename(&tmp, &self.path).map_err(w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        Settings::default().validate().unwrap();
    }

    #[test]
    fn validation_collects_all_problems() {
        let mut s = Settings::default();
        s.audio.buffer_ms = 5;
        s.audio.device_offsets_ms.insert("A".into(), 5000.0);
        s.audio.device_offsets_ms.insert("B".into(), f64::NAN);
        s.audio.capture_device = Some("C".into());
        s.audio.selected_devices = vec!["C".into()];
        match s.validate() {
            Err(SettingsError::Invalid(p)) => assert_eq!(p.len(), 4, "{p:?}"),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn roundtrip_persists() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path());
        let mut s = Settings::default();
        s.general.start_minimised = true;
        s.audio.selected_devices = vec!["Speakers".into(), "Headphones".into()];
        s.audio.device_offsets_ms.insert("Headphones".into(), 150.0);
        store.save(&s).unwrap();
        let (loaded, warn) = store.load();
        assert_eq!(loaded, s);
        assert!(warn.is_none());
        assert!(!dir.path().join("settings.json.tmp").exists());
    }

    #[test]
    fn missing_file_gives_defaults_silently() {
        let dir = tempfile::tempdir().unwrap();
        let (s, warn) = SettingsStore::new(dir.path()).load();
        assert_eq!(s, Settings::default());
        assert!(warn.is_none());
    }

    #[test]
    fn corrupt_file_is_quarantined() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path());
        std::fs::write(store.path(), "{ not json").unwrap();
        let (s, warn) = store.load();
        assert_eq!(s, Settings::default());
        assert!(warn.unwrap().contains("settings.json.bad"));
        assert!(dir.path().join("settings.json.bad").exists());
    }

    #[test]
    fn invalid_values_on_disk_are_quarantined_and_save_rejects_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path());
        std::fs::write(store.path(), r#"{"audio":{"bufferMs":1}}"#).unwrap();
        assert!(store.load().1.is_some());
        let mut s = Settings::default();
        s.audio.buffer_ms = 9999;
        assert!(matches!(store.save(&s), Err(SettingsError::Invalid(_))));
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path());
        std::fs::write(store.path(), r#"{"general":{"startMinimised":true,"future":1},"extra":2}"#).unwrap();
        let (s, warn) = store.load();
        assert!(warn.is_none());
        assert!(s.general.start_minimised);
        assert_eq!(s.audio.buffer_ms, 60);
    }
}
