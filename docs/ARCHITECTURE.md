# Architecture

## Process and thread model

```
              ┌────────────── synq-core::Engine (one owner thread) ──────────────┐
UI / CLI ───► │ commands · device polling (sync on only) · reconnect · targets   │
              └───────┬───────────────────────────────────────┬──────────────────┘
                      │ owns (CPAL streams are !Send)          │
   capture callback ──┴► capture ring ─► fan-out thread ─► device ring ─► device callback
   (WASAPI loopback)      (SPSC)         (wakes on unpark,    (SPSC)       (render: resample,
                                          maps channels)                    drift trim, delay)
```

* **Real-time threads** (the two audio callbacks) never lock, allocate or block. Verified for `render` by `render_bench`
  (counting allocator, 0 allocations). The capture callback additionally calls `Thread::unpark` (a non-blocking wake-up).
* **Fan-out thread** is not real-time. It sleeps until the capture callback unparks it; it wakes every 250 ms only to
  detect that capture went idle or to shut down.
* **Engine thread** blocks on a channel while sync is off; while on it wakes every 2 s to re-scan devices and retry failed streams.
* Streams are created and dropped only on the engine thread.

## Why "write to all devices at once" is not synchronisation

Devices differ in (1) pipeline latency (a wired DAC ~10 ms, Bluetooth 100–250 ms), (2) buffer size / callback timing and
(3) crystal clock error (tens to hundreds of ppm). A single ppm of error is 1 µs per second; 100 ppm drifts 6 ms per minute.
So alignment has to be established once *and* maintained.

## The shared timeline

Every captured frame has an index; frame *i* was captured at time *t_i = i / rate*. A sample must be heard at
`t_i + D` on every device, where `D = base_buffer + max_latency`.

Device *k* renders sample *i* when its buffer holds `target_k` frames of newer data, so it is heard at
`t_i + target_k / rate + latency_k`. Choosing

```
target_k = base + (max_latency − latency_k) + manual_offset_k      (synq-sync::latency::compensation_frames)
```

makes `target_k/rate + latency_k = base + max_latency` for all k. Devices with low latency simply hold more data back.

## Measuring "fill" precisely (synq-audio::timeline)

Capture arrives in bursts (~10 ms). Reading the ring length at a device's callback instant would give a sawtooth
whose phase differs per device, leaving up to one burst of misalignment even with a perfect controller (this showed up
as a ≈10 ms error in the first simulation). Instead:

```
fill = frames in the device ring + (captured_estimate − frames_distributed)
```

`captured_estimate` interpolates linearly inside the current packet (capped at the packet size, zero when idle).
This makes fill a continuous quantity independent of callback phase.

## Drift control (synq-sync::drift)

Each device's callback resamples ring data with ratio `r = r_nominal · (1 + c)`. A PI controller sets `c` (|c| ≤ 1000 ppm,
≈ 1.7 cents of pitch) from the offset `e = fill − target`:

* fill above target ⇒ device consumes too slowly ⇒ raise `r`; below ⇒ lower it.
* Closed loop: `e'' + 10⁻³·kp·e' + 10⁻³·ki·e = 0` (e in ms, gains in ppm/ms and ppm/(ms·s)). With `kp = 400`, `ki = 40`:
  ωₙ ≈ 0.2 rad/s, ζ ≈ 1, ≈ 5 s settling. (The first gains, kp = 4, ki = 2, gave ζ ≈ 0.04 and were caught by a test.)
* The integrator freezes while the output is clamped (anti-windup). A 5% EMA on `fill` removes callback-size jitter.

## Recovery and edge cases

| Event | Behaviour |
|---|---|
| Ring runs dry (underrun) | rest of buffer silent, counted, device re-primes to its target (re-aligning with the others) |
| Capture idle (loopback silence) | same, but *not* counted as an underrun |
| Ring overfills (> target + 200 ms) | excess dropped, counted as overrun, controller continues |
| Target changes > 10 ms (compensation update) | immediate realign: skip ahead, or re-prime |
| Target changes < 1 ms | ignored (hysteresis) |
| Device unplugged / stream error | stream and sink closed, state `failed`/`missing`, others unaffected; retried after 2 s backoff |
| Capture error | all streams closed (they depend on the capture format), capture restarted, outputs follow |
| Capture device selected as an output | refused (feedback); also checked on every device re-scan because the default device can change |

## Settings

JSON in `%APPDATA%\synq\settings.json`, validated on load and save, written to a temp file then renamed.
A corrupt or invalid file is moved to `settings.json.bad` and defaults are used (reported in About).
