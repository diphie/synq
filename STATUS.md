# synq — build status

Honest record of what exists, what is verified, and what is not.

## Done and tested (Linux, `cargo test`, 23 tests)
`crates/synq-sync` — dependency-free, allocation-free in the callback path:
- `ring`: lock-free SPSC f32 ring, overrun/underrun reported, 500k-sample threaded integrity test
- `resample`: streaming Catmull-Rom resampler with variable ratio (chunk-invariant to f32 rounding)
- `drift`: PI clock-drift controller; simulated ±800 ppm device clocks hold <1 ms offset, recover from +20 ms
- `latency`: per-device delay = max_latency − latency + manual offset
- `monitor`: atomic per-device counters and Locked/Correcting/OutOfSync classification

## Not started
synq-devices, synq-audio (WASAPI loopback via CPAL), synq-platform, synq-core, Tauri app, React UI,
tray, autostart, settings persistence, release build.

## Not verified on real hardware
Everything. No Windows audio, Bluetooth or WASAPI code exists yet, and this environment is Linux.
Drift gains are tuned against a fluid simulation; real callbacks add jitter and must be measured.
