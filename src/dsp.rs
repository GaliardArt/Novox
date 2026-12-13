//! Reusable digital signal-processing primitives for the audio worker.
//!
//! These processors are stateful and allocation-free after construction. They
//! are intended to run on the consumer/worker thread, never in CPAL's callback.

use std::f32::consts::PI;

use crate::{NovoxError, NovoxResult};

/// Downmix interleaved input into mono by averaging each frame's channels.
/// Non-finite input samples are treated as silence. Returns frames written.
pub fn downmix_interleaved(input: &[f32], channels: u16, output: &mut [f32]) -> NovoxResult<usize> {
    if channels == 0 {
        return Err(NovoxError::InvalidConfiguration(
            "downmix channel count must be greater than zero".into(),
        ));
    }
    let channel_count = usize::from(channels);
    if input.len() % channel_count != 0 {
        return Err(NovoxError::InvalidConfiguration(
            "interleaved input length must be divisible by channel count".into(),
        ));
    }

    let frames = (input.len() / channel_count).min(output.len());
    for (frame_index, output_sample) in output.iter_mut().take(frames).enumerate() {
        let start = frame_index * channel_count;
        let sum: f32 = input[start..start + channel_count]
            .iter()
            .map(|sample| if sample.is_finite() { *sample } else { 0.0 })
            .sum();
        *output_sample = sum / channel_count as f32;
    }
    Ok(frames)
}

/// Normalized biquad filter coefficients.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Coefficients {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

/// Stateful second-order IIR filter using transposed direct form II.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    coefficients: Coefficients,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub fn low_pass(sample_rate_hz: u32, cutoff_hz: f32, q: f32) -> NovoxResult<Self> {
        validate_filter(sample_rate_hz, cutoff_hz, q)?;
        let omega = 2.0 * PI * cutoff_hz / sample_rate_hz as f32;
        let cosine = omega.cos();
        let alpha = omega.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self::from_coefficients(
            (1.0 - cosine) / 2.0 / a0,
            (1.0 - cosine) / a0,
            (1.0 - cosine) / 2.0 / a0,
            -2.0 * cosine / a0,
            (1.0 - alpha) / a0,
        )
    }

    pub fn high_pass(sample_rate_hz: u32, cutoff_hz: f32, q: f32) -> NovoxResult<Self> {
        validate_filter(sample_rate_hz, cutoff_hz, q)?;
        let omega = 2.0 * PI * cutoff_hz / sample_rate_hz as f32;
        let cosine = omega.cos();
        let alpha = omega.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self::from_coefficients(
            (1.0 + cosine) / 2.0 / a0,
            -(1.0 + cosine) / a0,
            (1.0 + cosine) / 2.0 / a0,
            -2.0 * cosine / a0,
            (1.0 - alpha) / a0,
        )
    }

    /// Peaking equalizer band; positive gain boosts and negative gain attenuates.
    pub fn peaking_eq(
        sample_rate_hz: u32,
        center_hz: f32,
        q: f32,
        gain_db: f32,
    ) -> NovoxResult<Self> {
        validate_filter(sample_rate_hz, center_hz, q)?;
        if !gain_db.is_finite() || !(-24.0..=24.0).contains(&gain_db) {
            return Err(NovoxError::InvalidConfiguration(
                "EQ gain must be between -24 and +24 dB".into(),
            ));
        }

        let omega = 2.0 * PI * center_hz / sample_rate_hz as f32;
        let alpha = omega.sin() / (2.0 * q);
        let cosine = omega.cos();
        let amplitude = 10.0_f32.powf(gain_db / 40.0);
        let a0 = 1.0 + alpha / amplitude;

        Self::from_coefficients(
            (1.0 + alpha * amplitude) / a0,
            (-2.0 * cosine) / a0,
            (1.0 - alpha * amplitude) / a0,
            (-2.0 * cosine) / a0,
            (1.0 - alpha / amplitude) / a0,
        )
    }

    fn from_coefficients(b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> NovoxResult<Self> {
        let coefficients = Coefficients { b0, b1, b2, a1, a2 };
        if [b0, b1, b2, a1, a2].iter().any(|value| !value.is_finite()) {
            return Err(NovoxError::InvalidConfiguration(
                "filter coefficients must be finite".into(),
            ));
        }
        Ok(Self {
            coefficients,
            z1: 0.0,
            z2: 0.0,
        })
    }

    pub fn process_sample(&mut self, input: f32) -> f32 {
        if !input.is_finite() {
            return 0.0;
        }
        let c = self.coefficients;
        let output = c.b0 * input + self.z1;
        self.z1 = c.b1 * input - c.a1 * output + self.z2;
        self.z2 = c.b2 * input - c.a2 * output;
        if output.is_finite() {
            output
        } else {
            self.reset();
            0.0
        }
    }

    pub fn process_block(&mut self, samples: &mut [f32]) {
        for sample in samples {
            *sample = self.process_sample(*sample);
        }
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

fn validate_filter(sample_rate_hz: u32, frequency_hz: f32, q: f32) -> NovoxResult<()> {
    if sample_rate_hz == 0
        || !frequency_hz.is_finite()
        || frequency_hz <= 0.0
        || frequency_hz >= sample_rate_hz as f32 / 2.0
        || !q.is_finite()
        || q <= 0.0
    {
        return Err(NovoxError::InvalidConfiguration(
            "filter requires a valid sample rate, frequency below Nyquist and positive Q".into(),
        ));
    }
    Ok(())
}

/// Noise-gate configuration. Thresholds are expressed in dBFS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseGateConfig {
    pub threshold_db: f32,
    pub hysteresis_db: f32,
    pub attenuation_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
}

impl Default for NoiseGateConfig {
    fn default() -> Self {
        Self {
            threshold_db: -48.0,
            hysteresis_db: 6.0,
            attenuation_db: -60.0,
            attack_ms: 5.0,
            release_ms: 100.0,
        }
    }
}

impl NoiseGateConfig {
    pub fn validate(self) -> NovoxResult<()> {
        if !self.threshold_db.is_finite()
            || !(-100.0..=0.0).contains(&self.threshold_db)
            || !self.hysteresis_db.is_finite()
            || !(0.0..=24.0).contains(&self.hysteresis_db)
            || !self.attenuation_db.is_finite()
            || !(-100.0..=0.0).contains(&self.attenuation_db)
            || !self.attack_ms.is_finite()
            || self.attack_ms <= 0.0
            || !self.release_ms.is_finite()
            || self.release_ms <= 0.0
        {
            return Err(NovoxError::InvalidConfiguration(
                "invalid noise-gate threshold, hysteresis, attenuation or timing".into(),
            ));
        }
        Ok(())
    }
}

/// Stateful downward-expansion noise gate with smoothed detector and gain.
pub struct NoiseGate {
    config: NoiseGateConfig,
    sample_rate_hz: u32,
    envelope: f32,
    gain: f32,
    open_threshold: f32,
    close_threshold: f32,
    attenuation: f32,
    detector_attack: f32,
    detector_release: f32,
    gain_attack: f32,
    gain_release: f32,
    is_open: bool,
}

impl NoiseGate {
    pub fn new(config: NoiseGateConfig, sample_rate_hz: u32) -> NovoxResult<Self> {
        config.validate()?;
        if sample_rate_hz == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "noise-gate sample rate must be greater than zero".into(),
            ));
        }
        let open_threshold = db_to_linear(config.threshold_db);
        let close_threshold = db_to_linear(config.threshold_db - config.hysteresis_db);
        let attenuation = db_to_linear(config.attenuation_db);
        let detector_attack = smoothing_coefficient(config.attack_ms, sample_rate_hz);
        let detector_release = smoothing_coefficient(config.release_ms, sample_rate_hz);
        Ok(Self {
            config,
            sample_rate_hz,
            envelope: 0.0,
            gain: attenuation,
            open_threshold,
            close_threshold,
            attenuation,
            detector_attack,
            detector_release,
            gain_attack: detector_attack,
            gain_release: detector_release,
            is_open: false,
        })
    }

    pub fn process_sample(&mut self, input: f32) -> f32 {
        let input = if input.is_finite() { input } else { 0.0 };
        let magnitude = input.abs();
        let detector_coefficient = if magnitude > self.envelope {
            self.detector_attack
        } else {
            self.detector_release
        };
        self.envelope =
            detector_coefficient * self.envelope + (1.0 - detector_coefficient) * magnitude;

        if self.is_open {
            if self.envelope < self.close_threshold {
                self.is_open = false;
            }
        } else if self.envelope >= self.open_threshold {
            self.is_open = true;
        }

        let target_gain = if self.is_open { 1.0 } else { self.attenuation };
        let coefficient = if target_gain > self.gain {
            self.gain_attack
        } else {
            self.gain_release
        };
        self.gain = coefficient * self.gain + (1.0 - coefficient) * target_gain;
        input * self.gain
    }

    pub fn process_block(&mut self, samples: &mut [f32]) {
        for sample in samples {
            *sample = self.process_sample(*sample);
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn envelope(&self) -> f32 {
        self.envelope
    }

    pub fn reset(&mut self) {
        self.envelope = 0.0;
        self.gain = self.attenuation;
        self.is_open = false;
    }

    pub fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }

    pub fn config(&self) -> NoiseGateConfig {
        self.config
    }
}

fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

fn smoothing_coefficient(time_ms: f32, sample_rate_hz: u32) -> f32 {
    (-1.0 / (time_ms * 0.001 * sample_rate_hz as f32)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_frames() {
        let input = [1.0, -1.0, 0.5, 0.5, f32::NAN, 1.0];
        let mut output = [0.0; 3];
        assert_eq!(downmix_interleaved(&input, 2, &mut output).unwrap(), 3);
        assert_eq!(output, [0.0, 0.5, 0.5]);
    }

    #[test]
    fn rejects_invalid_downmix_input() {
        assert!(downmix_interleaved(&[1.0], 0, &mut [0.0]).is_err());
        assert!(downmix_interleaved(&[1.0, 2.0, 3.0], 2, &mut [0.0]).is_err());
    }

    #[test]
    fn high_pass_reduces_dc() {
        let mut filter = Biquad::high_pass(48_000, 100.0, std::f32::consts::FRAC_1_SQRT_2).unwrap();
        let mut output = 0.0;
        for _ in 0..20_000 {
            output = filter.process_sample(0.5);
        }
        assert!(output.abs() < 0.001);
    }

    #[test]
    fn peaking_eq_boosts_center_frequency() {
        let mut filter = Biquad::peaking_eq(48_000, 1_000.0, 1.0, 6.0).unwrap();
        let mut samples: Vec<f32> = (0..8192)
            .map(|index| (std::f32::consts::TAU * 1_000.0 * index as f32 / 48_000.0).sin())
            .collect();
        filter.process_block(&mut samples);
        let input_rms = (0..8192)
            .map(|index| {
                (std::f32::consts::TAU * 1_000.0 * index as f32 / 48_000.0)
                    .sin()
                    .powi(2)
            })
            .sum::<f32>()
            / 8192.0;
        let output_rms = samples.iter().map(|sample| sample * sample).sum::<f32>() / 8192.0;
        assert!(output_rms.sqrt() > input_rms.sqrt() * 1.4);
    }

    #[test]
    fn noise_gate_attenuates_silence_and_opens_for_signal() {
        let mut gate = NoiseGate::new(NoiseGateConfig::default(), 48_000).unwrap();
        for _ in 0..10_000 {
            gate.process_sample(0.0);
        }
        assert!(!gate.is_open());
        let mut output = 0.0;
        for _ in 0..2_000 {
            output = gate.process_sample(0.5);
        }
        assert!(gate.is_open());
        assert!(output > 0.45);
    }

    #[test]
    fn rejects_invalid_filter_and_gate_settings() {
        assert!(Biquad::low_pass(48_000, 24_000.0, 0.7).is_err());
        assert!(
            NoiseGate::new(
                NoiseGateConfig {
                    threshold_db: 1.0,
                    ..NoiseGateConfig::default()
                },
                48_000
            )
            .is_err()
        );
    }
}
