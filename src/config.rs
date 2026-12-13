use crate::{NovoxError, NovoxResult};
use serde::{Deserialize, Serialize};

/// Versioned, hardware-independent application settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub schema_version: u32,
    pub audio: AudioSettings,
    pub midi: MidiSettings,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            audio: AudioSettings::default(),
            midi: MidiSettings::default(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> NovoxResult<()> {
        if self.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(NovoxError::InvalidConfiguration(format!(
                "unsupported configuration schema {}; expected {}",
                self.schema_version, CONFIG_SCHEMA_VERSION
            )));
        }
        self.audio.validate()?;
        self.midi.validate()
    }
}

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSettings {
    pub sample_rate_hz: u32,
    pub buffer_size_frames: u32,
    pub input_channels: u16,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sample_rate_hz: 48_000,
            buffer_size_frames: 256,
            input_channels: 1,
        }
    }
}

impl AudioSettings {
    fn validate(&self) -> NovoxResult<()> {
        if !(8_000..=192_000).contains(&self.sample_rate_hz) {
            return Err(NovoxError::InvalidConfiguration(
                "audio sample rate must be between 8000 and 192000 Hz".into(),
            ));
        }
        if self.buffer_size_frames == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "audio buffer size must be greater than zero".into(),
            ));
        }
        if self.input_channels == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "at least one audio input channel is required".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiSettings {
    pub channel: u8,
    pub pitch_bend_enabled: bool,
    pub pitch_bend_range_semitones: u8,
}

impl Default for MidiSettings {
    fn default() -> Self {
        Self {
            channel: 1,
            pitch_bend_enabled: true,
            pitch_bend_range_semitones: 2,
        }
    }
}

impl MidiSettings {
    fn validate(&self) -> NovoxResult<()> {
        if !(1..=16).contains(&self.channel) {
            return Err(NovoxError::InvalidConfiguration(
                "MIDI channel must be between 1 and 16".into(),
            ));
        }
        if !(1..=12).contains(&self.pitch_bend_range_semitones) {
            return Err(NovoxError::InvalidConfiguration(
                "Pitch Bend range must be between 1 and 12 semitones".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(AppConfig::default().validate().is_ok());
    }

    #[test]
    fn rejects_invalid_midi_channel() {
        let config = AppConfig {
            midi: MidiSettings {
                channel: 17,
                ..MidiSettings::default()
            },
            ..AppConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_zero_audio_buffer() {
        let config = AppConfig {
            audio: AudioSettings {
                buffer_size_frames: 0,
                ..AudioSettings::default()
            },
            ..AppConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_unknown_schema_version() {
        let config = AppConfig {
            schema_version: 99,
            ..AppConfig::default()
        };
        assert!(config.validate().is_err());
    }
}
