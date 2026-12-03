//! CPAL backends: WASAPI on Windows.
//!
//! **Verification status:** these compile on Linux (ALSA) but have *not* been
//! run on Windows hardware. System capture is Windows-only: CPAL opens an
//! input stream on an *output* endpoint as a WASAPI loopback capture.

use crate::backend::*;
use crate::error::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use synq_devices::cpal_backend::find_output;
use synq_devices::DeviceId;

/// Frames converted per inner iteration inside callbacks (scratch is preallocated).
const SCRATCH_FRAMES: usize = 4096;

struct CpalStream {
    _stream: cpal::Stream,
}
impl StreamHandle for CpalStream {}

fn open_err<E: std::fmt::Display>(e: E) -> AudioError {
    AudioError::Open(e.to_string())
}

#[derive(Default, Clone, Copy)]
pub struct CpalOutput;

impl OutputBackend for CpalOutput {
    fn format(&self, id: &DeviceId) -> Result<StreamFormat, AudioError> {
        let dev = find_output(id)?;
        let cfg = dev.default_output_config().map_err(|e| AudioError::Format(e.to_string()))?;
        Ok(StreamFormat { sample_rate: cfg.sample_rate().0, channels: cfg.channels() })
    }

    fn open(
        &self,
        id: &DeviceId,
        format: StreamFormat,
        render: RenderFn,
        latency_us: Arc<AtomicU64>,
        errors: ErrorSink,
    ) -> Result<Box<dyn StreamHandle>, AudioError> {
        let dev = find_output(id)?;
        let supported = dev.default_output_config().map_err(|e| AudioError::Format(e.to_string()))?;
        if supported.sample_rate().0 != format.sample_rate || supported.channels() != format.channels {
            return Err(AudioError::Format("device format changed since it was probed".into()));
        }
        let cfg = supported.config();
        let ch = format.channels as usize;
        match supported.sample_format() {
            SampleFormat::F32 => build_out::<f32>(&dev, &cfg, ch, render, latency_us, errors),
            SampleFormat::I16 => build_out::<i16>(&dev, &cfg, ch, render, latency_us, errors),
            SampleFormat::I32 => build_out::<i32>(&dev, &cfg, ch, render, latency_us, errors),
            SampleFormat::U16 => build_out::<u16>(&dev, &cfg, ch, render, latency_us, errors),
            other => Err(AudioError::Format(format!("unsupported sample format {other:?}"))),
        }
    }
}

fn build_out<T>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    ch: usize,
    mut render: RenderFn,
    latency_us: Arc<AtomicU64>,
    errors: ErrorSink,
) -> Result<Box<dyn StreamHandle>, AudioError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let mut scratch = vec![0f32; SCRATCH_FRAMES * ch];
    let stream = dev
        .build_output_stream(
            cfg,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let ts = info.timestamp();
                if let Some(d) = ts.playback.duration_since(&ts.callback) {
                    // Buffer latency visible to CPAL only; transport latency
                    // (e.g. Bluetooth codec delay) needs a manual offset.
                    latency_us.store(d.as_micros() as u64, Ordering::Relaxed);
                }
                for chunk in data.chunks_mut(scratch.len()) {
                    let s = &mut scratch[..chunk.len()];
                    render(s);
                    for (o, i) in chunk.iter_mut().zip(s.iter()) {
                        *o = T::from_sample(i.clamp(-1.0, 1.0));
                    }
                }
            },
            move |e| errors(e.to_string()),
            None,
        )
        .map_err(open_err)?;
    stream.play().map_err(open_err)?;
    Ok(Box::new(CpalStream { _stream: stream }))
}

#[derive(Default, Clone, Copy)]
pub struct CpalCapture;

fn capture_device(device: Option<&str>) -> Result<cpal::Device, AudioError> {
    if !cfg!(windows) {
        return Err(AudioError::CaptureUnsupported(std::env::consts::OS.into()));
    }
    match device {
        Some(name) => find_output(&DeviceId(name.to_string())).map_err(Into::into),
        None => cpal::default_host()
            .default_output_device()
            .ok_or_else(|| AudioError::Device("no default output device".into())),
    }
}

impl CaptureBackend for CpalCapture {
    fn probe(&self, device: Option<&str>) -> Result<StreamFormat, AudioError> {
        let dev = capture_device(device)?;
        let cfg = dev.default_output_config().map_err(|e| AudioError::Format(e.to_string()))?;
        Ok(StreamFormat { sample_rate: cfg.sample_rate().0, channels: cfg.channels() })
    }

    fn open(
        &self,
        device: Option<&str>,
        format: StreamFormat,
        sink: CaptureSink,
        errors: ErrorSink,
    ) -> Result<Box<dyn StreamHandle>, AudioError> {
        let dev = capture_device(device)?;
        let supported = dev.default_output_config().map_err(|e| AudioError::Format(e.to_string()))?;
        if supported.sample_rate().0 != format.sample_rate || supported.channels() != format.channels {
            return Err(AudioError::Format("capture format changed since it was probed".into()));
        }
        let cfg = supported.config();
        let ch = format.channels as usize;
        match supported.sample_format() {
            SampleFormat::F32 => build_in::<f32>(&dev, &cfg, ch, sink, errors),
            SampleFormat::I16 => build_in::<i16>(&dev, &cfg, ch, sink, errors),
            SampleFormat::I32 => build_in::<i32>(&dev, &cfg, ch, sink, errors),
            SampleFormat::U16 => build_in::<u16>(&dev, &cfg, ch, sink, errors),
            other => Err(AudioError::Format(format!("unsupported sample format {other:?}"))),
        }
    }
}

fn build_in<T>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    ch: usize,
    mut sink: CaptureSink,
    errors: ErrorSink,
) -> Result<Box<dyn StreamHandle>, AudioError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let mut scratch = vec![0f32; SCRATCH_FRAMES * ch];
    // On Windows, an input stream built on a render endpoint is a loopback capture.
    let stream = dev
        .build_input_stream(
            cfg,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                for chunk in data.chunks(scratch.len()) {
                    let s = &mut scratch[..chunk.len()];
                    for (o, i) in s.iter_mut().zip(chunk.iter()) {
                        *o = f32::from_sample(*i);
                    }
                    sink.push(s, ch);
                }
            },
            move |e| errors(e.to_string()),
            None,
        )
        .map_err(open_err)?;
    stream.play().map_err(open_err)?;
    Ok(Box::new(CpalStream { _stream: stream }))
}
