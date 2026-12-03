//! Test support: a scriptable enumerator. Not used by the shipping app.

use crate::{classify, DeviceEnumerator, DeviceError, DeviceId, DeviceInfo};
use std::sync::Mutex;

#[derive(Default)]
pub struct MockEnumerator {
    devices: Mutex<Vec<DeviceInfo>>,
    fail: Mutex<bool>,
}

impl MockEnumerator {
    pub fn new(names: &[&str]) -> Self {
        let m = Self::default();
        m.set(names);
        m
    }
    pub fn set(&self, names: &[&str]) {
        *self.devices.lock().unwrap() = names
            .iter()
            .enumerate()
            .map(|(i, n)| DeviceInfo {
                id: DeviceId((*n).into()),
                name: (*n).into(),
                kind: classify(n),
                is_default: i == 0,
                sample_rate: Some(48_000),
                channels: Some(2),
            })
            .collect();
    }
    pub fn set_failing(&self, fail: bool) {
        *self.fail.lock().unwrap() = fail;
    }
}

impl DeviceEnumerator for MockEnumerator {
    fn output_devices(&self) -> Result<Vec<DeviceInfo>, DeviceError> {
        if *self.fail.lock().unwrap() {
            return Err(DeviceError::Backend("mock enumeration failure".into()));
        }
        Ok(self.devices.lock().unwrap().clone())
    }
}
