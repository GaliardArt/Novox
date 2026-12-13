//! Cross-platform audio input using CPAL and a bounded lock-free sample queue.
//!
//! The CPAL callback performs only sample conversion, bounded queue writes and
//! atomic counter updates. Consumers pull samples on a non-real-time thread.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use cpal::{
    FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use ringbuf::{
    HeapCons, HeapProd, HeapRb,
    traits::{Consumer, Producer, Split},
};

use crate::{NovoxError, NovoxResult};

/// Metadata for an available input device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub channels: u16,
    pub sample_rate_hz: u32,
    pub sample_format: String,
}

/// Enumerates audio input devices on the current operating system.
pub fn list_input_devices() -> NovoxResult<Vec<AudioDeviceInfo>> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|device| device.name().ok());

    let devices = host.input_devices().map_err(|error| {
        NovoxError::SubsystemUnavailable(format!(
            "could not enumerate audio input devices: {error}"
        ))
    })?;

    let mut result = Vec::new();
    for device in devices {
        let name = device.name().map_err(|error| {
            NovoxError::OperationFailed(format!("could not read audio device name: {error}"))
        })?;
        let supported = device.default_input_config().map_err(|error| {
            NovoxError::SubsystemUnavailable(format!(
                "could not read default input configuration for '{name}': {error}"
            ))
        })?;

        result.push(AudioDeviceInfo {
            is_default: default_name.as_deref() == Some(name.as_str()),
            name,
            channels: supported.channels(),
            sample_rate_hz: supported.sample_rate().0,
            sample_format: format!("{:?}", supported.sample_format()),
        });
    }

    Ok(result)
}

/// A running input stream and its non-blocking sample consumer.
pub struct AudioCapture {
    _stream: cpal::Stream,
    consumer: HeapCons<f32>,
    device_name: String,
    channels: u16,
    sample_rate_hz: u32,
    dropped_samples: Arc<AtomicU64>,
    stream_errors: Arc<AtomicU64>,
}

impl AudioCapture {
    /// Starts capture from a named input device, or the system default when
    /// no device name is supplied. Queue capacity is expressed in audio frames.
    pub fn start(device_name: Option<&str>, queue_capacity_frames: usize) -> NovoxResult<Self> {
        if queue_capacity_frames == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "audio queue capacity must be greater than zero frames".into(),
            ));
        }

        let host = cpal::default_host();
        let device = match device_name {
            Some(requested_name) => host
                .input_devices()
                .map_err(|error| {
                    NovoxError::SubsystemUnavailable(format!(
                        "could not enumerate audio input devices: {error}"
                    ))
                })?
                .find(|candidate| {
                    candidate
                        .name()
                        .is_ok_and(|candidate_name| candidate_name == requested_name)
                })
                .ok_or_else(|| {
                    NovoxError::SubsystemUnavailable(format!(
                        "audio input device '{requested_name}' was not found"
                    ))
                })?,
            None => host.default_input_device().ok_or_else(|| {
                NovoxError::SubsystemUnavailable(
                    "no default audio input device is available".into(),
                )
            })?,
        };

        let name = device.name().map_err(|error| {
            NovoxError::OperationFailed(format!("could not read audio device name: {error}"))
        })?;
        let supported = device.default_input_config().map_err(|error| {
            NovoxError::SubsystemUnavailable(format!(
                "could not get an input configuration for '{name}': {error}"
            ))
        })?;
        let sample_format = supported.sample_format();
        let config = supported.config();
        let channels = config.channels;
        let sample_rate_hz = config.sample_rate.0;
        let queue_capacity = queue_capacity_frames
            .checked_mul(usize::from(channels))
            .ok_or_else(|| {
                NovoxError::InvalidConfiguration("audio queue capacity is too large".into())
            })?;

        let ring = HeapRb::<f32>::new(queue_capacity);
        let (producer, consumer) = ring.split();
        let dropped_samples = Arc::new(AtomicU64::new(0));
        let stream_errors = Arc::new(AtomicU64::new(0));

        let stream = match sample_format {
            SampleFormat::F32 => build_input_stream::<f32>(
                &device,
                &config,
                producer,
                dropped_samples.clone(),
                stream_errors.clone(),
            ),
            SampleFormat::I16 => build_input_stream::<i16>(
                &device,
                &config,
                producer,
                dropped_samples.clone(),
                stream_errors.clone(),
            ),
            SampleFormat::U16 => build_input_stream::<u16>(
                &device,
                &config,
                producer,
                dropped_samples.clone(),
                stream_errors.clone(),
            ),
            unsupported => Err(NovoxError::SubsystemUnavailable(format!(
                "input sample format {unsupported:?} is not supported yet"
            ))),
        }?;

        stream.play().map_err(|error| {
            NovoxError::OperationFailed(format!(
                "could not start audio capture on '{name}': {error}"
            ))
        })?;

        Ok(Self {
            _stream: stream,
            consumer,
            device_name: name,
            channels,
            sample_rate_hz,
            dropped_samples,
            stream_errors,
        })
    }

    /// Reads up to output.len() interleaved samples without blocking.
    /// Returns the number of samples copied into output.
    pub fn read_samples(&mut self, output: &mut [f32]) -> usize {
        let mut read = 0;
        while read < output.len() {
            match self.consumer.try_pop() {
                Some(sample) => {
                    output[read] = sample;
                    read += 1;
                }
                None => break,
            }
        }
        read
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }

    /// Number of samples discarded because the bounded queue was full.
    pub fn dropped_samples(&self) -> u64 {
        self.dropped_samples.load(Ordering::Relaxed)
    }

    /// Number of asynchronous errors reported by the host audio backend.
    pub fn stream_error_count(&self) -> u64 {
        self.stream_errors.load(Ordering::Relaxed)
    }
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut producer: HeapProd<f32>,
    dropped_samples: Arc<AtomicU64>,
    stream_errors: Arc<AtomicU64>,
) -> NovoxResult<cpal::Stream>
where
    T: SizedSample + Sample + Send + 'static,
    f32: FromSample<T>,
{
    let error_counter = stream_errors;
    device
        .build_input_stream::<T, _, _>(
            config,
            move |input, _| {
                for sample in input {
                    if producer.try_push(sample.to_sample::<f32>()).is_err() {
                        dropped_samples.fetch_add(1, Ordering::Relaxed);
                    }
                }
            },
            move |_error| {
                error_counter.fetch_add(1, Ordering::Relaxed);
            },
            None,
        )
        .map_err(|error| {
            NovoxError::OperationFailed(format!("could not create audio input stream: {error}"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_queue_capacity_without_audio_hardware() {
        let result = AudioCapture::start(None, 0);
        assert!(matches!(result, Err(NovoxError::InvalidConfiguration(_))));
    }

    #[test]
    fn device_metadata_is_plain_data() {
        let info = AudioDeviceInfo {
            name: "Test microphone".into(),
            is_default: true,
            channels: 2,
            sample_rate_hz: 48_000,
            sample_format: "F32".into(),
        };
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate_hz, 48_000);
        assert!(info.is_default);
    }
}
