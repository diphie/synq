//! App facade: settings persistence, autostart wiring, launch behaviour.

use std::sync::Arc;
use std::time::Duration;
use synq_audio::testing::{MockCapture, MockOutput};
use synq_core::engine::{Backends, EngineOptions};
use synq_core::settings::{LaunchBehaviour, Settings, SettingsStore};
use synq_core::App;
use synq_devices::testing::MockEnumerator;
use synq_platform::{Autostart, MemoryAutostart};

struct Parts {
    cap: Arc<MockCapture>,
    auto: Arc<MemoryAutostart>,
}

fn new_app(dir: &std::path::Path) -> (App, Parts) {
    let cap = Arc::new(MockCapture::new(48_000, 2));
    let auto = Arc::new(MemoryAutostart::default());
    let app = App::new(
        dir,
        Backends { enumerator: Arc::new(MockEnumerator::new(&["Speakers", "Headphones"])), capture: cap.clone(), output: Arc::new(MockOutput::default()) },
        auto.clone(),
        EngineOptions { poll_interval: Duration::from_millis(50), settle_delay: Duration::from_millis(20), retry_backoff: Duration::from_millis(50) },
    )
    .unwrap();
    (app, Parts { cap, auto })
}

#[test]
fn settings_persist_across_restart_including_selection() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (app, _) = new_app(dir.path());
        app.set_device_selected("Headphones", true).unwrap();
        let mut s = app.settings();
        s.general.start_minimised = true;
        s.audio.buffer_ms = 120;
        app.update_settings(s).unwrap();
        app.shutdown();
    }
    let (app, _) = new_app(dir.path());
    let s = app.settings();
    assert_eq!(s.audio.selected_devices, vec!["Headphones".to_string()]);
    assert!(s.general.start_minimised);
    assert_eq!(s.audio.buffer_ms, 120);
    assert!(app.status().devices.iter().any(|d| d.id == "Headphones" && d.selected));
}

#[test]
fn autostart_follows_setting_and_failed_validation_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (app, p) = new_app(dir.path());
    let mut s = app.settings();
    s.general.start_with_windows = true;
    app.update_settings(s.clone()).unwrap();
    assert!(p.auto.is_enabled().unwrap());

    s.general.start_with_windows = false;
    s.audio.buffer_ms = 1; // invalid
    assert!(app.update_settings(s).is_err());
    assert!(p.auto.is_enabled().unwrap(), "rejected update must not touch autostart");
    assert!(app.settings().general.start_with_windows);
    let (on_disk, _) = SettingsStore::new(dir.path()).load();
    assert!(on_disk.general.start_with_windows);
}

#[test]
fn stale_autostart_registration_is_repaired_at_launch() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Settings::default();
    s.general.start_with_windows = true;
    SettingsStore::new(dir.path()).save(&s).unwrap();
    let (_app, p) = new_app(dir.path()); // MemoryAutostart starts disabled
    assert!(p.auto.is_enabled().unwrap());
}

#[test]
fn launch_behaviour_controls_sync_at_startup() {
    for (launch, last, expect) in [
        (LaunchBehaviour::AlwaysEnableSync, false, true),
        (LaunchBehaviour::NeverEnableSync, true, false),
        (LaunchBehaviour::ResumeLastState, true, true),
        (LaunchBehaviour::ResumeLastState, false, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        s.audio.capture_device = Some("CABLE Output".into());
        s.general.launch = launch;
        s.audio.last_sync_enabled = last;
        SettingsStore::new(dir.path()).save(&s).unwrap();
        let (app, p) = new_app(dir.path());
        assert_eq!(app.status().sync_enabled, expect, "{launch:?} last={last}");
        assert_eq!(p.cap.is_open(), expect);
    }
}

#[test]
fn sync_state_is_remembered_and_selecting_the_capture_device_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = new_app(dir.path());
    let mut s = app.settings();
    s.audio.capture_device = Some("Speakers".into());
    app.update_settings(s).unwrap();
    assert!(app.set_device_selected("Speakers", true).is_err());
    assert!(!app.settings().audio.selected_devices.contains(&"Speakers".to_string()));
    app.set_sync(true).unwrap();
    assert!(SettingsStore::new(dir.path()).load().0.audio.last_sync_enabled);
}
