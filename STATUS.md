# synq — build status

See README "Verification status" for the authoritative table. Summary:

- Tested here (Linux): synq-sync, synq-devices, synq-audio (incl. multi-device simulation), synq-platform (non-Windows paths), synq-core (settings, engine with mocks, app facade).
- Type-checked/built here: React UI, synq-cli, CPAL backends (compile only).
- Written but not compiled/run: src-tauri (Tauri shell), Windows registry autostart.
- Not run anywhere: real WASAPI loopback, real devices, Bluetooth, installer, idle resource usage.
