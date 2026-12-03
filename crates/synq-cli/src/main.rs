//! `synq-cli` — runs the engine with no GUI and no settings file.
//!
//! ```text
//! synq-cli devices
//! synq-cli run --capture "CABLE Output (VB-Audio Virtual Cable)" \
//!              --out "Speakers (Realtek(R) Audio)" --out "Headphones (WH-1000XM4)" \
//!              [--buffer-ms 60] [--offset "Headphones (WH-1000XM4)=150"]
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;
use std::time::Duration;
use synq_core::engine::{Backends, Engine, EngineConfig, EngineOptions};
use synq_core::status::{DeviceState, EngineStatus};
use synq_devices::{cpal_backend::CpalEnumerator, DeviceEnumerator};

fn usage() -> ! {
    eprintln!("usage:\n  synq-cli devices\n  synq-cli run --capture <output device name> --out <name> [--out <name> ...] [--buffer-ms N] [--offset <name>=<ms> ...]");
    std::process::exit(2)
}

fn devices() -> i32 {
    match CpalEnumerator.output_devices() {
        Ok(list) if list.is_empty() => {
            println!("no output devices found");
            1
        }
        Ok(list) => {
            for d in list {
                println!(
                    "{}{}\n    type: {:?}   format: {}",
                    d.name,
                    if d.is_default { "   [default]" } else { "" },
                    d.kind,
                    match (d.sample_rate, d.channels) {
                        (Some(r), Some(c)) => format!("{r} Hz, {c} ch"),
                        _ => "unknown".into(),
                    }
                );
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn print_status(s: &EngineStatus) {
    println!(
        "── {:?}  capture: {}{}  dropped: {}",
        s.state,
        if s.capture.running { "running" } else { "DOWN" },
        if s.capture.idle { " (idle: nothing playing)" } else { "" },
        s.capture.dropped_frames
    );
    if let Some(e) = &s.capture.error {
        println!("   capture error: {e}");
    }
    for d in s.devices.iter().filter(|d| d.selected) {
        match d.state {
            DeviceState::Active => println!(
                "   {:<40} {:?}  offset {:+.2} ms  drift {:+.0} ppm  comp {:.0} ms  under {} over {}",
                d.name, d.sync, d.offset_ms, d.correction_ppm, d.compensation_ms, d.underruns, d.overruns
            ),
            other => println!("   {:<40} {:?} {}", d.name, other, d.error.clone().unwrap_or_default()),
        }
    }
    if let Some(e) = &s.last_error {
        println!("   error: {e}");
    }
}

fn run(args: &[String]) -> i32 {
    let mut cfg = EngineConfig::default();
    let mut selected = BTreeSet::new();
    let mut offsets = BTreeMap::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| usage());
        match a.as_str() {
            "--capture" => cfg.capture_device = Some(val()),
            "--out" => {
                selected.insert(val());
            }
            "--buffer-ms" => cfg.buffer_ms = val().parse().unwrap_or_else(|_| usage()),
            "--offset" => {
                let v = val();
                let (n, ms) = v.rsplit_once('=').unwrap_or_else(|| usage());
                offsets.insert(n.to_string(), ms.parse::<f64>().unwrap_or_else(|_| usage()));
            }
            _ => usage(),
        }
    }
    if selected.is_empty() {
        usage();
    }
    cfg.selected = selected;
    cfg.offsets_ms = offsets;

    let engine = match Engine::start(Backends::system(), cfg, EngineOptions::default()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("could not start engine: {e}");
            return 1;
        }
    };
    if let Err(e) = engine.set_enabled(true) {
        eprintln!("error: {e}");
        return 1;
    }
    println!("synchronising — press Enter to stop");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().lock().lines().next();
        let _ = tx.send(());
    });
    while rx.recv_timeout(Duration::from_secs(1)).is_err() {
        print_status(&engine.status());
    }
    engine.shutdown();
    0
}

fn main() {
    synq_core::logging::init(&synq_platform::log_dir());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("devices") => devices(),
        Some("run") => run(&args[1..]),
        _ => usage(),
    };
    std::process::exit(code);
}
