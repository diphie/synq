# synq

A multi-device audio synchronisation engine for seamless, simultaneous playback across multiple outputs.

synq captures what Windows is playing (WASAPI loopback) and re-plays it on every output device you select
— wired speakers, USB DACs, Bluetooth headphones — lined up in time. Each device gets its own buffer,
latency compensation and clock-drift correction against one shared timeline. It lives in the system tray
and keeps playing when the window is closed.

> **Read [Verification status](#verification-status) before relying on anything here.** The synchronisation
> core is tested by simulation; the Windows audio, tray and installer code was written but has **not yet been run on Windows hardware**.

## How to use it (important: the capture device)

WASAPI loopback records everything rendered to one output endpoint, **including synq's own output if it plays to that endpoint**.
So the capture device must **not** also be a selected output (synq refuses to start in that case).

That means the recommended setup is:

1. Install a virtual audio device (e.g. VB-Audio Virtual Cable).
2. Set it as the **Windows default output**, so every app plays into it.
3. In synq, set **Capture device** to that virtual device and select your real speakers/headphones as outputs.

If instead you capture a physical device (say your main speakers) and play to the others, that physical device
also plays *directly* at its own hardware latency, which synq cannot delay, so it will be ahead of the rest.

## Verification status

| Area | Status |
|---|---|
| Ring buffer, resampler, drift controller, latency compensation, monitor | Unit tested (Linux) |
| Multi-device alignment: 3 devices, different rates / latencies / ±ppm clocks stay within 1 ms; ±500 ppm for 5 min with no underruns | Simulated (deterministic clock), not real audio |
| Engine: hot-unplug/replug, failing devices, stream and capture errors, feedback-loop refusal, compensation | Tested with mock backends (Linux) |
| Settings persistence/validation/corruption recovery, launch behaviour, autostart wiring | Tested (Linux, in-memory autostart) |
| React UI | Type-checks (strict) and builds; **not** exercised against a live backend |
| CPAL output + WASAPI loopback capture | Compiles (Linux/ALSA). **Never run on Windows.** Loopback relies on CPAL opening an input stream on a render endpoint |
| Registry autostart (`HKCU\...\Run`, Task Manager toggle) | Windows-only code; **not compiled or run** by the author |
| Tauri shell: tray, close-to-tray, single instance, installer | **Not compiled or run** (needs Rust ≥ 1.77 + WebView2) |
| Real-hardware sync accuracy, Bluetooth behaviour | **Untested** |

CI (`.github/workflows/ci.yml`) builds and tests on `windows-latest`; the first green Windows run is the real verification of the unverified rows.
Please record hardware results in [`docs/HARDWARE_TESTS.md`](docs/HARDWARE_TESTS.md).

## Build

Prerequisites on Windows: Rust ≥ 1.77 (MSVC toolchain), Node ≥ 20, WebView2 (preinstalled on Windows 10/11).

```powershell
cargo test --workspace                  # engine, sync, settings (no hardware needed)
cargo run --release -p synq-cli -- devices
npm --prefix ui ci
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                         # development
cargo tauri build                       # installer: src-tauri/target/release/bundle/nsis/
```

### Hardware test without the GUI

```powershell
cargo run --release -p synq-cli -- devices
cargo run --release -p synq-cli -- run `
  --capture "CABLE Output (VB-Audio Virtual Cable)" `
  --out "Speakers (Realtek(R) Audio)" --out "Headphones (WH-1000XM4)" `
  --offset "Headphones (WH-1000XM4)=150"
```

It prints per-device sync state, offset (ms), drift correction (ppm), applied delay and under/overrun counts once a second.

## Layout

```
crates/synq-sync      ring buffer, resampler, drift controller, latency maths, monitor (no dependencies)
crates/synq-devices   device model, classification, hot-plug diff, CPAL enumeration
crates/synq-audio     capture/output backends, per-device pipeline, fan-out, shared timeline
crates/synq-platform  autostart, config/log directories
crates/synq-core      settings, engine controller, status model, App facade (no Tauri)
crates/synq-cli       headless runner / hardware test tool
src-tauri             Tauri 2 shell (tray, window behaviour, IPC) — separate build
ui                    React + TypeScript + Tailwind
docs                  architecture, hardware test log
```

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for how synchronisation works.

## Performance (measured)

`cargo run --release -p synq-audio --example render_bench` (Linux container, so indicative only):
one 10 ms audio callback costs ≈ 6 µs for a stereo 48 kHz device (≈ 0.06 % of one core), ≈ 15 µs for 8 channels,
with **zero heap allocations** across 20,000 callbacks. Idle CPU, memory and startup time of the full Windows app have **not** been measured yet.

Design choices for low overhead: lock-free rings, no Tokio (nothing needs it), the engine thread blocks on a channel when sync is off,
the UI emitter sleeps on a condvar while the window is hidden, release profile uses LTO, `codegen-units = 1`, `panic = "abort"`, stripped.

## Known limitations

- **No hot-plug notifications.** CPAL has none, so while sync is on the engine re-scans devices every 2 s (and on Refresh). A native `IMMNotificationClient` listener would remove the polling.
- **Latency is only partly knowable.** CPAL reports buffer latency, not Bluetooth codec/transport delay. Use the per-device **latency offset** setting and adjust by ear.
- **Loopback delivers nothing during silence.** The engine detects that (`idle`), does not count it as an underrun, and re-primes when audio resumes.
- **Device identity is the device name** (CPAL has no stable endpoint ID); duplicates get `#2`, `#3`.
- **Shared-mode WASAPI only**; sample rate follows the Windows format of each device and synq resamples (cubic). No exclusive mode.
- **Capture is Windows-only.** The backend sits behind a trait for other platforms later.
- Capture format changes (e.g. changing the default device's format in Windows) end the capture stream; the engine restarts it within a couple of seconds.
- The repository URL in `src-tauri/Cargo.toml` / workspace `Cargo.toml` is a placeholder; set it to the real one.

## License

MIT © 2026 Arthur
