//! Device model and discovery.
//!
//! CPAL 0.15 exposes no stable endpoint ID, so a device is identified by its
//! name. Two endpoints with the same name get a `" #2"`, `" #3"` suffix in
//! enumeration order; that suffix can change if devices are re-ordered by the
//! OS, which is a documented limitation.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[cfg(feature = "cpal-backend")]
pub mod cpal_backend;
pub mod testing;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub String);

impl DeviceId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Speakers,
    Headphones,
    Bluetooth,
    Usb,
    Hdmi,
    Virtual,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub is_default: bool,
    /// Default mix format reported by the OS, when it could be queried.
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
}

#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    #[error("audio backend error: {0}")]
    Backend(String),
    #[error("device not found: {0}")]
    NotFound(String),
}

pub trait DeviceEnumerator: Send + Sync {
    fn output_devices(&self) -> Result<Vec<DeviceInfo>, DeviceError>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeviceEvent {
    Added(DeviceInfo),
    Removed(DeviceId),
}

/// Best-effort type guess from the endpoint name. Returns `Unknown` rather
/// than guessing when no keyword matches.
pub fn classify(name: &str) -> DeviceKind {
    let n = name.to_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if has(&["bluetooth", "a2dp", "hands-free", "airpods"]) {
        DeviceKind::Bluetooth
    } else if has(&["virtual", "vb-audio", "voicemeeter", "cable input", "cable output"]) {
        DeviceKind::Virtual
    } else if has(&["hdmi", "displayport", "display audio"]) {
        DeviceKind::Hdmi
    } else if has(&["usb"]) {
        DeviceKind::Usb
    } else if has(&["headphone", "headset", "earphone", "earbud"]) {
        DeviceKind::Headphones
    } else if has(&["speaker", "lautsprecher", "luidspreker"]) {
        DeviceKind::Speakers
    } else {
        DeviceKind::Unknown
    }
}

/// Make names unique: second and later duplicates get `" #n"`.
pub fn unique_ids(names: &[String]) -> Vec<DeviceId> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    names
        .iter()
        .map(|n| {
            let c = seen.entry(n.as_str()).or_insert(0);
            *c += 1;
            if *c == 1 {
                DeviceId(n.clone())
            } else {
                DeviceId(format!("{n} #{c}"))
            }
        })
        .collect()
}

/// Hot-plug diff between two enumerations.
pub fn diff(old: &[DeviceInfo], new: &[DeviceInfo]) -> Vec<DeviceEvent> {
    let mut ev = Vec::new();
    for o in old {
        if !new.iter().any(|n| n.id == o.id) {
            ev.push(DeviceEvent::Removed(o.id.clone()));
        }
    }
    for n in new {
        if !old.iter().any(|o| o.id == n.id) {
            ev.push(DeviceEvent::Added(n.clone()));
        }
    }
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(name.into()),
            name: name.into(),
            kind: classify(name),
            is_default: false,
            sample_rate: None,
            channels: None,
        }
    }

    #[test]
    fn classification_by_keyword() {
        assert_eq!(classify("Headphones (2- WH-1000XM4 Hands-Free)"), DeviceKind::Bluetooth);
        assert_eq!(classify("Speakers (Realtek(R) Audio)"), DeviceKind::Speakers);
        assert_eq!(classify("Headset (USB Audio)"), DeviceKind::Usb);
        assert_eq!(classify("LG ULTRAWIDE (NVIDIA High Definition Audio) HDMI"), DeviceKind::Hdmi);
        assert_eq!(classify("CABLE Input (VB-Audio Virtual Cable)"), DeviceKind::Virtual);
        assert_eq!(classify("Mystery Output"), DeviceKind::Unknown);
    }

    #[test]
    fn duplicate_names_get_suffixes() {
        let ids = unique_ids(&["A".into(), "B".into(), "A".into(), "A".into()]);
        let s: Vec<_> = ids.iter().map(|i| i.as_str()).collect();
        assert_eq!(s, ["A", "B", "A #2", "A #3"]);
    }

    #[test]
    fn diff_detects_add_and_remove() {
        let old = vec![info("A"), info("B")];
        let new = vec![info("B"), info("C")];
        let ev = diff(&old, &new);
        assert_eq!(ev.len(), 2);
        assert!(ev.contains(&DeviceEvent::Removed(DeviceId("A".into()))));
        assert!(matches!(&ev[1], DeviceEvent::Added(d) if d.name == "C"));
        assert!(diff(&new, &new).is_empty());
    }
}
