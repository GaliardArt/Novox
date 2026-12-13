//! Cross-platform audio input using CPAL and a bounded lock-free sample queue.
//!
//! The CPAL callback performs only sample conversion, bounded queue writes and
//! atomic counter updates. Consumers pull samples and calculate meters on a
//! non-real-time thread.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use cpal::{
    BufferSize, FromSample, Sample, SampleFormat, SampleRate, SizedSample,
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

/// Requested audio stream settings. Unspecified values use the device defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCaptureOptions {
    pub sample_rate_hz: Option<u32>,
    pub input_channels: Option<u16>,
    pub buffer_size_frames: Option<u32>,
    pub queue_capacity_frames: usize,
}

impl Default for AudioCaptureOptions {
    fn default() -> Self {
        Self {
            sample_rate_hz: None,
            input_channels: None,
            buffer_size_frames: None,
            queue_capacity_frames: 16_384,
        }
    }
}

impl AudioCaptureOptions {
    pub fn validate(&self) -> NovoxResult<()> {
        if self.sample_rate_hz == Some(0) {
            return Err(NovoxError::InvalidConfiguration(
                "audio sample rate must be greater than zero".into(),
            ));
        }
        if self.input_channels == Some(0) {
            return Err(NovoxError::InvalidConfiguration(
                "audio input channel count must be greater than zero".into(),
            ));
        }
        if self.buffer_size_frames == Some(0) {
            return Err(NovoxError::InvalidConfiguration(
                "audio buffer size must be greater than zero frames".into(),
            ));
        }
        if self.queue_capacity_frames == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "audio queue capacity must be greater than zero frames".into(),
            ));
        }
        Ok(())
    }
}

/// Peak and RMS levels for a block of normalized audio samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioLevel {
    pub peak: f32,
    pub rms: f32,
    pub sample_count: usize,
}

impl AudioLevel {
    /// Measures finite samples without allocating memory.
    pub fn measure(samples: &[f32]) -> Self {
        let mut peak = 0.0_f32;
        let mut sum_squares = 0.0_f64;
        let mut sample_count = 0_usize;

        for &sample in samples {
            if sample.is_finite() {
                peak = peak.max(sample.abs());
                sum_squares += f64::from(sample) * f64::from(sample);
                sample_count += 1;
            }
        }

        let rms = if sample_count == 0 {
            0.0
        } else {
            (sum_squares / sample_count as f64).sqrt() as f32
        };

        Self {
            peak,
            rms,
            sample_count,
        }
    }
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
    buffer_size_frames: Option<u32>,
    sample_format: String,
    dropped_samples: Arc<AtomicU64>,
    stream_errors: Arc<AtomicU64>,
}

impl AudioCapture {
    /// Starts capture using device defaults and the requested queue capacity.
    pub fn start(device_name: Option<&str>, queue_capacity_frames: usize) -> NovoxResult<Self> {
        Self::start_with_options(
            device_name,
            AudioCaptureOptions {
                queue_capacity_frames,
                ..AudioCaptureOptions::default()
            },
        )
    }

    /// Starts capture from a named device, or the system default when no name
    /// is supplied. Requested channels and sample rates are checked against the
    /// device's supported input configurations before opening the stream.
    pub fn start_with_options(
        device_name: Option<&str>,
        options: AudioCaptureOptions,
    ) -> NovoxResult<Self> {
        options.validate()?;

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
        let default_config = device.default_input_config().map_err(|error| {
            NovoxError::SubsystemUnavailable(format!(
                "could not get an input configuration for '{name}': {error}"
            ))
        })?;

        let (mut config, sample_format) =
            if options.sample_rate_hz.is_some() || options.input_channels.is_some() {
                let ranges = device.supported_input_configs().map_err(|error| {
                    NovoxError::SubsystemUnavailable(format!(
                        "could not query supported input configurations for '{name}': {error}"
                    ))
                })?;

                let range = ranges
                    .find(|range| {
                        options
                            .input_channels
                            .is_none_or(|channels| range.channels() == channels)
                            && options.sample_rate_hz.is_none_or(|rate| {
                                rate >= range.min_sample_rate().0
                                    && rate <= range.max_sample_rate().0
                            })
                            && is_supported_sample_format(range.sample_format())
                    })
                    .ok_or_else(|| {
                        NovoxError::InvalidConfiguration(format!(
                            "device '{name}' does not support the requested channel count or sample rate"
                        ))
                    })?;

                let sample_rate = options.sample_rate_hz.unwrap_or_else(|| {
                    default_config.sample_rate().0.clamp(
                        range.min_sample_rate().0,
                        range.max_sample_rate().0,
                    )
                });
                let selected = range.with_sample_rate(SampleRate(sample_rate));
                (selected.config(), selected.sample_format())
            } else {
                (default_config.config(), default_config.sample_format())
            };

        if let Some(frames) = options.buffer_size_frames {
            config.buffer_size = BufferSize::Fixed(frames);
        }

        let channels = config.channels;
        let sample_rate_hz = config.sample_rate.0;
        let buffer_size_frames = match config.buffer_size {
            BufferSize::Fixed(frames) => Some(frames),
            BufferSize::Default => None,
        };
        let queue_capacity = options
            .queue_capacity_frames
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
            buffer_size_frames,
            sample_format: format!("{sample_format:?}"),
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

    pub fn buffer_size_frames(&self) -> Option<u32> {
        self.buffer_size_frames
    }

    pub fn sample_format(&self) -> &str {
        &self.sample_format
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

fn is_supported_sample_format(format: SampleFormat) -> bool {
    matches!(
        format,
        SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
    )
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
                for &sample in input {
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
    fn capture_options_reject_zero_values() {
        let options = AudioCaptureOptions {
            sample_rate_hz: Some(0),
            ..AudioCaptureOptions::default()
        };
        assert!(options.validate().is_err());

        let options = AudioCaptureOptions {
            input_channels: Some(0),
            ..AudioCaptureOptions::default()
        };
        assert!(options.validate().is_err());

        let options = AudioCaptureOptions {
            buffer_size_frames: Some(0),
            ..AudioCaptureOptions::default()
        };
        assert!(options.validate().is_err());
    }

    #[test]
    fn default_capture_options_are_valid() {
        assert!(AudioCaptureOptions::default().validate().is_ok());
    }

    #[test]
    fn audio_level_measures_peak_and_rms() {
        let level = AudioLevel::measure(&[0.5, -0.5, 0.0]);
        assert!((level.peak - 0.5).abs() < 0.0001);
        assert!((level.rms - 0.408_248_3).abs() < 0.0001);
        assert_eq!(level.sample_count, 3);
    }

    #[test]
    fn audio_level_ignores_non_finite_samples() {
        let level = AudioLevel::measure(&[f32::NAN, f32::INFINITY]);
        assert_eq!(
            level,
            AudioLevel {
                peak: 0.0,
                rms: 0.0,
                sample_count: 0
            }
        );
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
