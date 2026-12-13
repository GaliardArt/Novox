//! Monophonic fundamental-frequency estimation using the YIN algorithm.
//!
//! The estimator is deterministic and hardware-independent. Scratch buffers are
//! allocated at construction so processing a frame does not allocate memory.

use crate::{NovoxError, NovoxResult};
use crate::dsp::{Biquad, NoiseGate, NoiseGateConfig, downmix_interleaved};

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Configuration for a YIN fundamental-frequency estimator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YinConfig {
    pub sample_rate_hz: u32,
    pub min_frequency_hz: f32,
    pub max_frequency_hz: f32,
    /// YIN cumulative-mean-normalized-difference threshold (typically 0.10–0.20).
    pub threshold: f32,
    /// Minimum accepted confidence, calculated as 1 - the normalized difference.
    pub min_confidence: f32,
    /// Reject frames whose RMS level is below this value (normalized audio).
    pub min_rms: f32,
}

impl Default for YinConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: 48_000,
            min_frequency_hz: 55.0,
            max_frequency_hz: 1_000.0,
            threshold: 0.15,
            min_confidence: 0.65,
            min_rms: 0.005,
        }
    }
}

impl YinConfig {
    pub fn validate(self) -> NovoxResult<()> {
        if self.sample_rate_hz == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "YIN sample rate must be greater than zero".into(),
            ));
        }
        if !self.min_frequency_hz.is_finite()
            || !self.max_frequency_hz.is_finite()
            || self.min_frequency_hz <= 0.0
            || self.max_frequency_hz <= self.min_frequency_hz
            || self.max_frequency_hz >= self.sample_rate_hz as f32 / 2.0
        {
            return Err(NovoxError::InvalidConfiguration(
                "YIN frequency range must be positive, increasing and below Nyquist".into(),
            ));
        }
        if !self.threshold.is_finite() || !(0.0..1.0).contains(&self.threshold) {
            return Err(NovoxError::InvalidConfiguration(
                "YIN threshold must be between 0 and 1".into(),
            ));
        }
        if !self.min_confidence.is_finite() || !(0.0..=1.0).contains(&self.min_confidence) {
            return Err(NovoxError::InvalidConfiguration(
                "YIN minimum confidence must be between 0 and 1".into(),
            ));
        }
        if !self.min_rms.is_finite() || self.min_rms < 0.0 {
            return Err(NovoxError::InvalidConfiguration(
                "YIN minimum RMS must be finite and non-negative".into(),
            ));
        }
        Ok(())
    }
}

/// A MIDI note and its deviation from equal temperament.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MusicalPitch {
    /// MIDI note number, 0 through 127.
    pub midi_note: u8,
    /// Note name without octave, e.g. "A".
    pub note_name: &'static str,
    /// Scientific pitch octave, e.g. A4 = MIDI 69.
    pub octave: i8,
    /// Deviation from the nearest equal-tempered note in cents.
    pub cents_offset: f32,
    /// Fractional MIDI note before rounding.
    pub fractional_midi_note: f32,
}

/// Convert a positive frequency to the nearest MIDI note.
pub fn frequency_to_midi(frequency_hz: f32) -> Option<MusicalPitch> {
    if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
        return None;
    }

    let fractional = 69.0 + 12.0 * (frequency_hz / 440.0).log2();
    if !(0.0..=127.0).contains(&fractional) {
        return None;
    }

    let rounded = fractional.round() as u8;
    Some(MusicalPitch {
        midi_note: rounded,
        note_name: NOTE_NAMES[usize::from(rounded % 12)],
        octave: (i16::from(rounded) / 12 - 1) as i8,
        cents_offset: (fractional - f32::from(rounded)) * 100.0,
        fractional_midi_note: fractional,
    })
}

/// Result of a successful fundamental-frequency estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchEstimate {
    pub frequency_hz: f32,
    /// YIN confidence from 0 (weak) to 1 (strong).
    pub confidence: f32,
    pub pitch: MusicalPitch,
}

/// Stateful YIN estimator with preallocated scratch storage.
pub struct YinEstimator {
    config: YinConfig,
    min_tau: usize,
    max_tau: usize,
    difference: Vec<f32>,
    normalized_difference: Vec<f32>,
}

impl YinEstimator {
    pub fn new(config: YinConfig) -> NovoxResult<Self> {
        config.validate()?;
        let sample_rate = config.sample_rate_hz as f32;
        let min_tau = (sample_rate / config.max_frequency_hz).floor().max(1.0) as usize;
        let max_tau = (sample_rate / config.min_frequency_hz).ceil() as usize;

        Ok(Self {
            config,
            min_tau,
            max_tau,
            difference: vec![0.0; max_tau + 1],
            normalized_difference: vec![1.0; max_tau + 1],
        })
    }

    pub fn config(&self) -> YinConfig {
        self.config
    }

    /// Estimate the strongest monophonic fundamental in one audio frame.
    ///
    /// Returns None for silence, insufficient frame length, out-of-range pitch,
    /// or a frame that does not meet the configured YIN confidence threshold.
    /// The caller should provide mono, normalized floating-point samples.
    pub fn estimate(&mut self, samples: &[f32]) -> Option<PitchEstimate> {
        if samples.len() <= self.max_tau * 2 {
            return None;
        }

        let mut sum_squares = 0.0_f64;
        let mut finite_count = 0_usize;
        for &sample in samples {
            if sample.is_finite() {
                sum_squares += f64::from(sample) * f64::from(sample);
                finite_count += 1;
            }
        }
        if finite_count == 0 {
            return None;
        }
        let rms = (sum_squares / finite_count as f64).sqrt() as f32;
        if rms < self.config.min_rms {
            return None;
        }

        self.difference.fill(0.0);
        self.normalized_difference.fill(1.0);

        for tau in 1..=self.max_tau {
            let limit = samples.len() - tau;
            let mut sum = 0.0_f64;
            for index in 0..limit {
                let first = finite_sample(samples[index]);
                let second = finite_sample(samples[index + tau]);
                let delta = f64::from(first - second);
                sum += delta * delta;
            }
            self.difference[tau] = sum as f32;
        }

        let mut running_sum = 0.0_f64;
        for tau in 1..=self.max_tau {
            running_sum += f64::from(self.difference[tau]);
            self.normalized_difference[tau] = if running_sum > f64::EPSILON {
                (f64::from(self.difference[tau]) * tau as f64 / running_sum) as f32
            } else {
                1.0
            };
        }

        let mut selected_tau = None;
        for tau in self.min_tau..=self.max_tau {
            if self.normalized_difference[tau] < self.config.threshold {
                let mut local_minimum = tau;
                while local_minimum < self.max_tau
                    && self.normalized_difference[local_minimum + 1]
                        < self.normalized_difference[local_minimum]
                {
                    local_minimum += 1;
                }
                selected_tau = Some(local_minimum);
                break;
            }
        }

        let tau = selected_tau?;
        let confidence = (1.0 - self.normalized_difference[tau]).clamp(0.0, 1.0);
        if confidence < self.config.min_confidence {
            return None;
        }

        let refined_tau = parabolic_interpolation(&self.normalized_difference, tau);
        if !refined_tau.is_finite() || refined_tau <= 0.0 {
            return None;
        }

        let frequency_hz = self.config.sample_rate_hz as f32 / refined_tau;
        if frequency_hz < self.config.min_frequency_hz
            || frequency_hz > self.config.max_frequency_hz
        {
            return None;
        }

        Some(PitchEstimate {
            frequency_hz,
            confidence,
            pitch: frequency_to_midi(frequency_hz)?,
        })
    }
}


/// Complete worker-thread analysis configuration, connecting input cleanup to YIN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchProcessorConfig {
    pub yin: YinConfig,
    pub input_channels: u16,
    pub frame_capacity: usize,
    pub high_pass_hz: f32,
    pub eq_center_hz: f32,
    pub eq_q: f32,
    pub eq_gain_db: f32,
    pub noise_gate: NoiseGateConfig,
}

impl Default for PitchProcessorConfig {
    fn default() -> Self {
        Self {
            yin: YinConfig::default(),
            input_channels: 1,
            frame_capacity: 4_096,
            high_pass_hz: 40.0,
            eq_center_hz: 1_000.0,
            eq_q: std::f32::consts::FRAC_1_SQRT_2,
            eq_gain_db: 0.0,
            noise_gate: NoiseGateConfig::default(),
        }
    }
}

/// Integrated, allocation-free-per-frame mono DSP and pitch-analysis pipeline.
///
/// Feed interleaved samples from AudioCapture on a worker thread. The pipeline
/// downmixes, gates, filters and estimates pitch in that order. It must never
/// be called from the CPAL real-time callback.
pub struct PitchProcessor {
    config: PitchProcessorConfig,
    mono_buffer: Vec<f32>,
    noise_gate: NoiseGate,
    high_pass: Biquad,
    equalizer: Biquad,
    estimator: YinEstimator,
}

impl PitchProcessor {
    pub fn new(config: PitchProcessorConfig) -> NovoxResult<Self> {
        config.yin.validate()?;
        if config.input_channels == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "pitch processor requires at least one input channel".into(),
            ));
        }
        let required_capacity = ((config.yin.sample_rate_hz as f32
            / config.yin.min_frequency_hz)
            .ceil() as usize)
            * 2
            + 1;
        if config.frame_capacity < required_capacity {
            return Err(NovoxError::InvalidConfiguration(format!(
                "pitch processor frame capacity must be at least {required_capacity} samples"
            )));
        }

        let noise_gate = NoiseGate::new(config.noise_gate, config.yin.sample_rate_hz)?;
        let high_pass = Biquad::high_pass(
            config.yin.sample_rate_hz,
            config.high_pass_hz,
            std::f32::consts::FRAC_1_SQRT_2,
        )?;
        let equalizer = Biquad::peaking_eq(
            config.yin.sample_rate_hz,
            config.eq_center_hz,
            config.eq_q,
            config.eq_gain_db,
        )?;
        let estimator = YinEstimator::new(config.yin)?;

        Ok(Self {
            config,
            mono_buffer: vec![0.0; config.frame_capacity],
            noise_gate,
            high_pass,
            equalizer,
            estimator,
        })
    }

    /// Process one interleaved input frame and return its detected pitch, if any.
    pub fn process_interleaved(
        &mut self,
        interleaved_samples: &[f32],
    ) -> NovoxResult<Option<PitchEstimate>> {
        let frames = interleaved_samples.len() / usize::from(self.config.input_channels);
        if frames > self.mono_buffer.len() {
            return Err(NovoxError::InvalidConfiguration(
                "audio frame exceeds the configured pitch processor capacity".into(),
            ));
        }

        let written = downmix_interleaved(
            interleaved_samples,
            self.config.input_channels,
            &mut self.mono_buffer,
        )?;
        if written == 0 {
            return Ok(None);
        }

        let mono = &mut self.mono_buffer[..written];
        self.noise_gate.process_block(mono);
        self.high_pass.process_block(mono);
        self.equalizer.process_block(mono);
        Ok(self.estimator.estimate(mono))
    }

    pub fn reset(&mut self) {
        self.noise_gate.reset();
        self.high_pass.reset();
        self.equalizer.reset();
    }

    pub fn config(&self) -> PitchProcessorConfig {
        self.config
    }
}

fn finite_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

fn parabolic_interpolation(values: &[f32], index: usize) -> f32 {
    if index == 0 || index + 1 >= values.len() {
        return index as f32;
    }

    let left = values[index - 1];
    let center = values[index];
    let right = values[index + 1];
    let denominator = left - 2.0 * center + right;
    if denominator.abs() < 1.0e-12 {
        return index as f32;
    }

    index as f32 + 0.5 * (left - right) / denominator
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(frequency_hz: f32, sample_rate_hz: u32, length: usize) -> Vec<f32> {
        (0..length)
            .map(|index| {
                (std::f32::consts::TAU * frequency_hz * index as f32 / sample_rate_hz as f32).sin()
                    * 0.7
            })
            .collect()
    }


    #[test]
    fn integrated_processor_detects_tone_from_stereo_input() {
        let config = PitchProcessorConfig {
            input_channels: 2,
            ..PitchProcessorConfig::default()
        };
        let mut processor = PitchProcessor::new(config).unwrap();
        let mono = sine_wave(440.0, 48_000, 4096);
        let mut stereo = Vec::with_capacity(mono.len() * 2);
        for sample in mono {
            stereo.extend_from_slice(&[sample, sample]);
        }
        let estimate = processor.process_interleaved(&stereo).unwrap().unwrap();
        assert!((estimate.frequency_hz - 440.0).abs() < 1.0);
        assert_eq!(estimate.pitch.midi_note, 69);
    }

    #[test]
    fn processor_rejects_frames_larger_than_preallocated_capacity() {
        let config = PitchProcessorConfig {
            frame_capacity: 4096,
            ..PitchProcessorConfig::default()
        };
        let mut processor = PitchProcessor::new(config).unwrap();
        let oversized = vec![0.0; 8192];
        assert!(processor.process_interleaved(&oversized).is_err());
    }

    #[test]
    fn detects_a4_from_sine_wave() {
        let mut estimator = YinEstimator::new(YinConfig::default()).unwrap();
        let samples = sine_wave(440.0, 48_000, 4096);
        let estimate = estimator.estimate(&samples).unwrap();
        assert!((estimate.frequency_hz - 440.0).abs() < 1.0);
        assert_eq!(estimate.pitch.midi_note, 69);
        assert_eq!(estimate.pitch.note_name, "A");
        assert_eq!(estimate.pitch.octave, 4);
        assert!(estimate.confidence >= 0.99);
    }

    #[test]
    fn detects_low_voice_frequency() {
        let mut estimator = YinEstimator::new(YinConfig::default()).unwrap();
        let samples = sine_wave(82.41, 48_000, 4096);
        let estimate = estimator.estimate(&samples).unwrap();
        assert!((estimate.frequency_hz - 82.41).abs() < 1.0);
        assert_eq!(estimate.pitch.midi_note, 40);
    }

    #[test]
    fn rejects_silence_and_short_frames() {
        let mut estimator = YinEstimator::new(YinConfig::default()).unwrap();
        assert!(estimator.estimate(&vec![0.0; 4096]).is_none());
        assert!(estimator.estimate(&vec![0.5; 128]).is_none());
    }

    #[test]
    fn rejects_invalid_configuration() {
        let config = YinConfig {
            min_frequency_hz: 1_000.0,
            max_frequency_hz: 55.0,
            ..YinConfig::default()
        };
        assert!(YinEstimator::new(config).is_err());
    }

    #[test]
    fn frequency_conversion_uses_equal_temperament() {
        let pitch = frequency_to_midi(440.0).unwrap();
        assert_eq!(pitch.midi_note, 69);
        assert_eq!(pitch.note_name, "A");
        assert_eq!(pitch.octave, 4);
        assert!(pitch.cents_offset.abs() < 0.001);
        assert!(frequency_to_midi(0.0).is_none());
        assert!(frequency_to_midi(f32::NAN).is_none());
    }

    #[test]
    fn rejects_frequency_outside_midi_note_range() {
        assert!(frequency_to_midi(1.0).is_none());
        assert!(frequency_to_midi(20_000.0).is_none());
    }
}
