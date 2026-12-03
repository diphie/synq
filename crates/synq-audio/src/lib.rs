//! Audio engine building blocks. Nothing here depends on Tauri or any UI.
//!
//! Data flow:
//!
//! ```text
//! capture callback ──► capture ring ──► fan-out thread ──► per-device ring ──► device callback
//!   (WASAPI loopback)    (SPSC)        (channel mapping)       (SPSC)        (resample + drift + delay)
//! ```
//!
//! Only the two callbacks are real-time; they never lock, allocate or block.

pub mod backend;
pub mod error;
pub mod fanout;
pub mod pipeline;
pub mod testing;
pub mod timeline;

#[cfg(feature = "cpal-backend")]
pub mod cpal_backend;

pub use backend::*;
pub use error::AudioError;
