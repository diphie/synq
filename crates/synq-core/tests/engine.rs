//! Engine behaviour against mock backends (no hardware, no simulated success:
//! mock streams only exist so reconnection/feedback/data-flow logic can run).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use synq_audio::testing::{MockCapture, MockOutput};
use synq_core::engine::{Backends, Engine, EngineConfig, EngineError, EngineOptions};
use synq_core::status::{DeviceState, EngineState};
use synq_devices::testing::MockEnumerator;

struct Rig {
    en: Arc<MockEnumerator>,
    cap: Arc<MockCapture>,
    out: Arc<MockOutput>,
    engine: Engine,
}

fn rig(devices: &[&str], selected: &[&str]) -> Rig {
    let en = Arc::new(MockEnumerator::new(devices));
    let cap = Arc::new(MockCapture::new(48_000, 2));
    let out = Arc::new(MockOutput::default());
    let cfg = EngineConfig {
        capture_device: Some("CABLE Output (Virtual)".into()),
        buffer_ms: 40,
        selected: selected.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>(),
        ..Default::default()
    };
    let opts = EngineOptions { poll_interval: Duration::from_millis(30), settle_delay: Duration::from_millis(20), retry_backoff: Duration::from_millis(60) };
    let engine = Engine::start(
        Backends { enumerator: en.clone(), capture: cap.clone(), output: out.clone() },
        cfg,
        opts,
    )
    .unwrap();
    Rig { en, cap, out, engine }
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for: {what}");
}

fn dev_state(r: &Rig, id: &str) -> Option<DeviceState> {
    r.engine.status().devices.iter().find(|d| d.id == id).map(|d| d.state)
}

#[test]
fn refuses_feedback_loop_with_explicit_capture_device() {
    let r = rig(&["Speakers", "Headphones"], &["Speakers"]);
    r.engine
        .configure(EngineConfig { capture_device: Some("Speakers".into()), selected: ["Speakers".to_string()].into(), ..Default::default() })
        .unwrap_err();
    // old configuration kept → still enableable
    r.engine.set_enabled(true).unwrap();
    assert!(r.cap.is_open());
}

#[test]
fn refuses_feedback_loop_when_default_output_is_both_capture_and_output() {
    let en = Arc::new(MockEnumerator::new(&["Speakers"])); // first device is the default
    let cap = Arc::new(MockCapture::new(48_000, 2));
    let out = Arc::new(MockOutput::default());
    let cfg = EngineConfig { capture_device: None, selected: ["Speakers".to_string()].into(), ..Default::default() };
    let e = Engine::start(Backends { enumerator: en, capture: cap.clone(), output: out }, cfg, EngineOptions::default()).unwrap();
    assert!(matches!(e.set_enabled(true), Err(EngineError::FeedbackLoop(n)) if n == "Speakers"));
    assert!(!cap.is_open());
    assert_eq!(e.status().state, EngineState::Stopped);
    assert!(e.status().last_error.unwrap().contains("feedback"));
}

#[test]
fn audio_reaches_every_selected_device_with_channel_mapping() {
    let r = rig(&["A", "B", "C"], &["A", "B", "C"]);
    r.out.set_format("C", 48_000, 1); // mono device
    r.engine.set_enabled(true).unwrap();
    wait_until("all outputs open", || r.engine.status().active_outputs == 3);

    // Feed 400 ms of constant stereo audio in 10 ms packets.
    for _ in 0..40 {
        assert!(r.cap.push(&vec![0.5f32; 480 * 2]));
    }
    let mut stereo = vec![0f32; 480 * 2];
    let mut mono = vec![0f32; 480];
    wait_until("device A produces audio", || {
        r.out.render("A", &mut stereo);
        stereo.iter().filter(|s| (**s - 0.5).abs() < 1e-3).count() > 900
    });
    wait_until("device C produces audio", || {
        r.out.render("C", &mut mono);
        mono.iter().filter(|s| (**s - 0.5).abs() < 1e-3).count() > 450
    });
    r.out.render("B", &mut stereo);
    assert!(stereo.iter().all(|s| s.abs() <= 0.5 + 1e-3));
}

#[test]
fn hot_unplug_and_replug_without_crashing() {
    let r = rig(&["A", "B"], &["A", "B"]);
    r.engine.set_enabled(true).unwrap();
    wait_until("both active", || r.engine.status().active_outputs == 2);

    r.en.set(&["A"]); // B unplugged
    wait_until("B marked missing and closed", || dev_state(&r, "B") == Some(DeviceState::Missing) && !r.out.is_open("B"));
    assert_eq!(dev_state(&r, "A"), Some(DeviceState::Active), "other devices keep playing");
    assert_eq!(r.engine.status().state, EngineState::Running);

    r.en.set(&["A", "B"]); // replugged
    wait_until("B active again", || dev_state(&r, "B") == Some(DeviceState::Active));
    assert_eq!(r.out.open_count("B"), 2);
}

#[test]
fn failing_device_is_reported_and_retried_without_affecting_others() {
    let r = rig(&["A", "B"], &["A", "B"]);
    r.out.set_fail_open("B", true);
    r.engine.set_enabled(true).unwrap();
    wait_until("B failed", || dev_state(&r, "B") == Some(DeviceState::Failed));
    let st = r.engine.status();
    assert!(st.devices.iter().find(|d| d.id == "B").unwrap().error.as_ref().unwrap().contains("mock open failure"));
    assert_eq!(dev_state(&r, "A"), Some(DeviceState::Active));
    r.out.set_fail_open("B", false);
    wait_until("B recovers", || dev_state(&r, "B") == Some(DeviceState::Active));
}

#[test]
fn stream_error_closes_and_reopens_device() {
    let r = rig(&["A"], &["A"]);
    r.engine.set_enabled(true).unwrap();
    wait_until("A active", || dev_state(&r, "A") == Some(DeviceState::Active));
    r.out.trigger_error("A", "device removed");
    wait_until("A reopened", || r.out.open_count("A") == 2 && dev_state(&r, "A") == Some(DeviceState::Active));
}

#[test]
fn capture_failure_recovers_and_outputs_follow() {
    let r = rig(&["A"], &["A"]);
    r.engine.set_enabled(true).unwrap();
    wait_until("A active", || dev_state(&r, "A") == Some(DeviceState::Active));
    r.cap.set_fail(true);
    r.cap.trigger_error("capture device lost");
    wait_until("degraded with error", || {
        let s = r.engine.status();
        s.state == EngineState::Degraded && !s.capture.running && s.capture.error.is_some()
    });
    r.cap.set_fail(false);
    wait_until("capture and output back", || {
        let s = r.engine.status();
        s.state == EngineState::Running && s.capture.running
    });
}

#[test]
fn latency_compensation_delays_the_faster_device() {
    let r = rig(&["Wired", "BT"], &["Wired", "BT"]);
    r.engine.set_enabled(true).unwrap();
    wait_until("both active", || r.engine.status().active_outputs == 2);
    r.out.set_latency_ms("Wired", 10.0);
    r.out.set_latency_ms("BT", 100.0);
    wait_until("compensation applied", || {
        let s = r.engine.status();
        let w = s.devices.iter().find(|d| d.id == "Wired").unwrap();
        let b = s.devices.iter().find(|d| d.id == "BT").unwrap();
        (w.compensation_ms - 90.0).abs() < 1.0 && b.compensation_ms.abs() < 1.0
    });
    // manual offset adds delay
    let mut cfg = EngineConfig { capture_device: Some("CABLE Output (Virtual)".into()), buffer_ms: 40, selected: ["Wired".to_string(), "BT".to_string()].into(), ..Default::default() };
    cfg.offsets_ms.insert("BT".into(), 25.0);
    r.engine.configure(cfg).unwrap();
    wait_until("manual offset applied", || {
        let s = r.engine.status();
        (s.devices.iter().find(|d| d.id == "BT").unwrap().compensation_ms - 25.0).abs() < 1.0
    });
}

#[test]
fn deselecting_closes_output_and_disable_stops_everything() {
    let r = rig(&["A", "B"], &["A", "B"]);
    r.engine.set_enabled(true).unwrap();
    wait_until("both active", || r.engine.status().active_outputs == 2);
    r.engine
        .configure(EngineConfig { capture_device: Some("CABLE Output (Virtual)".into()), buffer_ms: 40, selected: ["A".to_string()].into(), ..Default::default() })
        .unwrap();
    wait_until("B closed", || !r.out.is_open("B"));
    r.engine.set_enabled(false).unwrap();
    assert!(!r.out.is_open("A") && !r.cap.is_open());
    assert_eq!(r.engine.status().state, EngineState::Stopped);
}

#[test]
fn enumeration_failure_is_reported_not_fatal() {
    let r = rig(&["A"], &["A"]);
    r.en.set_failing(true);
    r.engine.refresh().unwrap();
    assert!(r.engine.status().last_error.unwrap().contains("could not list audio devices"));
    r.en.set_failing(false);
    r.engine.refresh().unwrap();
}

#[test]
fn shutdown_is_idempotent_and_commands_fail_cleanly_afterwards() {
    let r = rig(&["A"], &["A"]);
    r.engine.set_enabled(true).unwrap();
    r.engine.shutdown();
    r.engine.shutdown();
    assert!(matches!(r.engine.set_enabled(true), Err(EngineError::Stopped)));
    assert!(!r.cap.is_open());
}
