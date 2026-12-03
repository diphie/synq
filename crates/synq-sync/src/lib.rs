//! Synchronisation primitives for synq.
//!
//! # Model
//!
//! A single capture stream defines the **shared timeline**: every captured
//! frame gets a monotonically increasing index (`u64`). Each output device owns
//! an independent [`ring::RingProducer`]/[`ring::RingConsumer`] pair, fed from
//! that timeline by the engine thread. Inside a device's audio callback the
//! consumer side is read through a [`resample::Resampler`] whose ratio is
//! trimmed by a [`drift::DriftController`] so that the device's buffer fill
//! level stays at a fixed target. Because every device holds the *same* fill
//! target (plus a per-device offset from [`latency::compensation_frames`]),
//! equal-latency alignment follows from the shared timeline rather than from
//! "writing at the same time".
//!
//! Nothing in the per-callback path (`ring`, `resample`, `drift`) allocates,
//! locks, or blocks.

pub mod drift;
pub mod latency;
pub mod monitor;
pub mod resample;
pub mod ring;
