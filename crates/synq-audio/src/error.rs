#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("system audio capture is not implemented on this operating system ({0})")]
    CaptureUnsupported(String),
    #[error("device error: {0}")]
    Device(String),
    #[error("unsupported stream format: {0}")]
    Format(String),
    #[error("failed to open stream: {0}")]
    Open(String),
    #[error("invalid pipeline parameters: {0}")]
    Params(String),
}

impl From<synq_devices::DeviceError> for AudioError {
    fn from(e: synq_devices::DeviceError) -> Self {
        AudioError::Device(e.to_string())
    }
}
