//! CPAL-based enumeration (WASAPI on Windows).

use crate::{classify, unique_ids, DeviceEnumerator, DeviceError, DeviceId, DeviceInfo};
use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Default, Clone, Copy)]
pub struct CpalEnumerator;

fn host_err<E: std::fmt::Display>(e: E) -> DeviceError {
    DeviceError::Backend(e.to_string())
}

/// All output endpoints paired with their unique IDs, in OS order.
pub fn list_output_endpoints() -> Result<Vec<(DeviceId, cpal::Device)>, DeviceError> {
    let host = cpal::default_host();
    let devices: Vec<cpal::Device> = host.output_devices().map_err(host_err)?.collect();
    let names: Vec<String> = devices
        .iter()
        .map(|d| d.name().unwrap_or_else(|_| "Unknown device".to_string()))
        .collect();
    Ok(unique_ids(&names).into_iter().zip(devices).collect())
}

pub fn find_output(id: &DeviceId) -> Result<cpal::Device, DeviceError> {
    list_output_endpoints()?
        .into_iter()
        .find(|(i, _)| i == id)
        .map(|(_, d)| d)
        .ok_or_else(|| DeviceError::NotFound(id.0.clone()))
}

pub fn default_output_name() -> Option<String> {
    cpal::default_host().default_output_device().and_then(|d| d.name().ok())
}

impl DeviceEnumerator for CpalEnumerator {
    fn output_devices(&self) -> Result<Vec<DeviceInfo>, DeviceError> {
        let default = default_output_name();
        let mut first_default_seen = false;
        Ok(list_output_endpoints()?
            .into_iter()
            .map(|(id, dev)| {
                let name = dev.name().unwrap_or_else(|_| id.0.clone());
                let cfg = dev.default_output_config().ok();
                let is_default = !first_default_seen && default.as_deref() == Some(name.as_str());
                first_default_seen |= is_default;
                DeviceInfo {
                    kind: classify(&name),
                    is_default,
                    sample_rate: cfg.as_ref().map(|c| c.sample_rate().0),
                    channels: cfg.as_ref().map(|c| c.channels()),
                    id,
                    name,
                }
            })
            .collect())
    }
}
