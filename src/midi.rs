//! Cross-platform MIDI output routing and message encoding.
//!
//! Device enumeration and dispatch are performed on a worker thread, never
//! from the real-time audio callback. The native backend is provided by midir
//! (ALSA on Linux and WinMM on Windows).

use midir::{MidiOutput, MidiOutputConnection};
use crate::tracking::{NoteEvent, TrackingEvents};
use crate::{NovoxError, NovoxResult};

/// MIDI output port discovered from the operating system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiPortInfo {
    pub index: usize,
    pub name: String,
}

/// MIDI output settings. Channel numbering is 1-based as shown by music apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiOutputConfig {
    pub channel: u8,
    pub pitch_bend_enabled: bool,
    pub pitch_bend_range_semitones: u8,
}

impl Default for MidiOutputConfig {
    fn default() -> Self {
        Self {
            channel: 1,
            pitch_bend_enabled: true,
            pitch_bend_range_semitones: 2,
        }
    }
}

impl MidiOutputConfig {
    pub fn validate(self) -> NovoxResult<()> {
        if !(1..=16).contains(&self.channel) {
            return Err(NovoxError::InvalidConfiguration(
                "MIDI output channel must be between 1 and 16".into(),
            ));
        }
        if !(1..=12).contains(&self.pitch_bend_range_semitones) {
            return Err(NovoxError::InvalidConfiguration(
                "MIDI Pitch Bend range must be between 1 and 12 semitones".into(),
            ));
        }
        Ok(())
    }

    fn channel_nibble(self) -> u8 {
        self.channel - 1
    }
}

impl From<crate::config::MidiSettings> for MidiOutputConfig {
    fn from(settings: crate::config::MidiSettings) -> Self {
        Self {
            channel: settings.channel,
            pitch_bend_enabled: settings.pitch_bend_enabled,
            pitch_bend_range_semitones: settings.pitch_bend_range_semitones,
        }
    }
}

/// Active connection to one native MIDI output destination.
///
/// Keep this object on the MIDI/analysis worker thread. Sending MIDI messages
/// may call into the OS backend and must not happen in CPAL's audio callback.
pub struct MidiRouter {
    connection: MidiOutputConnection,
    config: MidiOutputConfig,
    connected_port_name: String,
}

impl MidiRouter {
    /// Enumerate available MIDI output destinations.
    pub fn available_ports(client_name: &str) -> NovoxResult<Vec<MidiPortInfo>> {
        let output = MidiOutput::new(client_name)
            .map_err(|error| backend_error("initialize MIDI output", error))?;
        let ports = output.ports();
        ports
            .iter()
            .enumerate()
            .map(|(index, port)| {
                let name = output
                    .port_name(port)
                    .map_err(|error| backend_error("read MIDI port name", error))?;
                Ok(MidiPortInfo { index, name })
            })
            .collect()
    }

    /// Connect to a port by its current enumeration index.
    pub fn connect(
        client_name: &str,
        port_index: usize,
        config: MidiOutputConfig,
    ) -> NovoxResult<Self> {
        config.validate()?;
        let output = MidiOutput::new(client_name)
            .map_err(|error| backend_error("initialize MIDI output", error))?;
        let ports = output.ports();
        let port = ports.get(port_index).ok_or_else(|| {
            NovoxError::OperationFailed(format!(
                "MIDI output port index {port_index} does not exist"
            ))
        })?;
        let port_name = output
            .port_name(port)
            .map_err(|error| backend_error("read MIDI port name", error))?;
        let connection = output
            .connect(port, "NOVOX MIDI Output")
            .map_err(|error| backend_error("connect MIDI output", error))?;

        let mut router = Self {
            connection,
            config,
            connected_port_name: port_name,
        };
        if config.pitch_bend_enabled {
            router.configure_pitch_bend_range()?;
        }
        Ok(router)
    }

    pub fn connected_port_name(&self) -> &str {
        &self.connected_port_name
    }

    pub fn config(&self) -> MidiOutputConfig {
        self.config
    }

    /// Send one complete MIDI message.
    pub fn send_raw(&mut self, message: &[u8]) -> NovoxResult<()> {
        if message.is_empty() {
            return Err(NovoxError::InvalidConfiguration(
                "MIDI message cannot be empty".into(),
            ));
        }
        self.connection
            .send(message)
            .map_err(|error| backend_error("send MIDI message", error))
    }

    pub fn send_note_on(&mut self, note: u8, velocity: u8) -> NovoxResult<()> {
        validate_data_byte(note, "MIDI note")?;
        validate_data_byte(velocity, "MIDI velocity")?;
        if velocity == 0 {
            return Err(NovoxError::InvalidConfiguration(
                "MIDI Note On velocity must be greater than zero".into(),
            ));
        }
        self.send_raw(&note_on_message(self.config.channel_nibble(), note, velocity))
    }

    pub fn send_note_off(&mut self, note: u8) -> NovoxResult<()> {
        validate_data_byte(note, "MIDI note")?;
        self.send_raw(&note_off_message(self.config.channel_nibble(), note))
    }

    /// Forward a stable tracker frame to the connected instrument.
    ///
    /// Note transitions arrive as NoteOff followed by NoteOn, preserving the
    /// lifecycle ordering established by the tracker.
    pub fn send_tracking_events(&mut self, events: &TrackingEvents) -> NovoxResult<()> {
        for event in events.iter() {
            match event {
                NoteEvent::NoteOn {
                    note, confidence, ..
                } => {
                    let velocity = confidence_to_velocity(confidence);
                    self.send_note_on(note, velocity)?;
                }
                NoteEvent::NoteOff { note } => self.send_note_off(note)?,
            }
        }
        Ok(())
    }

    /// Send Pitch Bend for an offset in cents relative to the currently held note.
    pub fn send_pitch_bend_cents(&mut self, cents: f32) -> NovoxResult<()> {
        if !cents.is_finite() {
            return Err(NovoxError::InvalidConfiguration(
                "Pitch Bend cents offset must be finite".into(),
            ));
        }
        if !self.config.pitch_bend_enabled {
            return Ok(());
        }
        let value = cents_to_pitch_bend(cents, self.config.pitch_bend_range_semitones);
        self.send_pitch_bend_value(value)
    }

    /// Calculate and send Pitch Bend for a measured frequency around a MIDI note.
    pub fn send_pitch_bend_for_frequency(
        &mut self,
        frequency_hz: f32,
        reference_note: u8,
    ) -> NovoxResult<()> {
        validate_data_byte(reference_note, "reference MIDI note")?;
        if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
            return Err(NovoxError::InvalidConfiguration(
                "Pitch Bend frequency must be finite and greater than zero".into(),
            ));
        }
        let cents = frequency_offset_cents(frequency_hz, reference_note)?;
        self.send_pitch_bend_cents(cents)
    }

    pub fn reset_pitch_bend(&mut self) -> NovoxResult<()> {
        if !self.config.pitch_bend_enabled {
            return Ok(());
        }
        self.send_pitch_bend_value(8192)
    }

    /// Send MIDI CC 123 (All Notes Off) on the configured channel.
    pub fn all_notes_off(&mut self) -> NovoxResult<()> {
        self.send_raw(&[0xB0 | self.config.channel_nibble(), 123, 0])
    }

    fn configure_pitch_bend_range(&mut self) -> NovoxResult<()> {
        let channel = 0xB0 | self.config.channel_nibble();
        let semitones = self.config.pitch_bend_range_semitones;
        for message in [
            [channel, 101, 0],       // RPN MSB: Pitch Bend Sensitivity
            [channel, 100, 0],       // RPN LSB
            [channel, 6, semitones], // Data Entry MSB: semitones
            [channel, 38, 0],        // Data Entry LSB: cents
            [channel, 101, 127],     // RPN null
            [channel, 100, 127],
        ] {
            self.send_raw(&message)?;
        }
        Ok(())
    }

    fn send_pitch_bend_value(&mut self, value: u16) -> NovoxResult<()> {
        let value = value.min(16_383);
        self.send_raw(&pitch_bend_message(self.config.channel_nibble(), value))
    }
}

impl Drop for MidiRouter {
    fn drop(&mut self) {
        let _ = self.all_notes_off();
        let _ = self.reset_pitch_bend();
    }
}

fn confidence_to_velocity(confidence: f32) -> u8 {
    (confidence.clamp(0.0, 1.0) * 126.0)
        .round()
        .clamp(1.0, 127.0) as u8
}

fn frequency_offset_cents(frequency_hz: f32, reference_note: u8) -> NovoxResult<f32> {
    validate_data_byte(reference_note, "reference MIDI note")?;
    if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
        return Err(NovoxError::InvalidConfiguration(
            "Pitch Bend frequency must be finite and greater than zero".into(),
        ));
    }
    let reference_hz = 440.0 * 2.0_f32.powf((f32::from(reference_note) - 69.0) / 12.0);
    Ok(1200.0 * (frequency_hz / reference_hz).log2())
}

fn note_on_message(channel_nibble: u8, note: u8, velocity: u8) -> [u8; 3] {
    [0x90 | channel_nibble, note, velocity]
}

fn note_off_message(channel_nibble: u8, note: u8) -> [u8; 3] {
    [0x80 | channel_nibble, note, 0]
}

fn pitch_bend_message(channel_nibble: u8, value: u16) -> [u8; 3] {
    let [lsb, msb] = pitch_bend_data_bytes(value);
    [0xE0 | channel_nibble, lsb, msb]
}

fn backend_error(context: &str, error: impl std::fmt::Display) -> NovoxError {
    NovoxError::OperationFailed(format!("{context}: {error}"))
}

fn validate_data_byte(value: u8, label: &str) -> NovoxResult<()> {
    if value > 127 {
        return Err(NovoxError::InvalidConfiguration(format!(
            "{label} must be between 0 and 127"
        )));
    }
    Ok(())
}

/// Map a cents offset to the MIDI 14-bit Pitch Bend range (0..=16383).
/// Zero cents is centered at 8192; the configured semitone range maps to
/// the two extremes.
pub fn cents_to_pitch_bend(cents: f32, range_semitones: u8) -> u16 {
    let range_cents = f32::from(range_semitones.max(1)) * 100.0;
    let normalized = (cents / range_cents).clamp(-1.0, 1.0);
    (8192.0 + normalized * 8192.0).round().clamp(0.0, 16_383.0) as u16
}

/// Split a 14-bit Pitch Bend value into MIDI least-significant and most-significant bytes.
pub fn pitch_bend_data_bytes(value: u16) -> [u8; 2] {
    let value = value.min(16_383);
    [(value & 0x7F) as u8, ((value >> 7) & 0x7F) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_channel_and_bend_range() {
        assert!(MidiOutputConfig::default().validate().is_ok());
        let from_app = MidiOutputConfig::from(crate::config::MidiSettings {
            channel: 3,
            pitch_bend_enabled: false,
            pitch_bend_range_semitones: 5,
        });
        assert_eq!(from_app.channel, 3);
        assert!(!from_app.pitch_bend_enabled);
        assert_eq!(from_app.pitch_bend_range_semitones, 5);
        assert!(
            MidiOutputConfig {
                channel: 0,
                ..MidiOutputConfig::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            MidiOutputConfig {
                channel: 17,
                ..MidiOutputConfig::default()
            }
            .validate()
            .is_err()
        );
        assert!(MidiOutputConfig {
            pitch_bend_range_semitones: 0,
            ..MidiOutputConfig::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn channel_is_converted_from_one_based_to_status_nibble() {
        assert_eq!(
            MidiOutputConfig {
                channel: 1,
                ..MidiOutputConfig::default()
            }
            .channel_nibble(),
            0
        );
        assert_eq!(
            MidiOutputConfig {
                channel: 16,
                ..MidiOutputConfig::default()
            }
            .channel_nibble(),
            15
        );
    }

    #[test]
    fn note_messages_use_correct_status_and_data_bytes() {
        assert_eq!(note_on_message(0, 69, 100), [0x90, 69, 100]);
        assert_eq!(note_on_message(9, 60, 127), [0x99, 60, 127]);
        assert_eq!(note_off_message(0, 69), [0x80, 69, 0]);
        assert_eq!(note_off_message(9, 60), [0x89, 60, 0]);
    }

    #[test]
    fn tracker_confidence_maps_to_valid_note_velocity() {
        assert_eq!(confidence_to_velocity(0.0), 1);
        assert_eq!(confidence_to_velocity(0.65), 82);
        assert_eq!(confidence_to_velocity(1.0), 126);
        assert_eq!(confidence_to_velocity(2.0), 126);
    }

    #[test]
    fn frequency_offset_is_measured_against_reference_note() {
        assert!(frequency_offset_cents(440.0, 69).unwrap().abs() < 0.001);
        assert!((frequency_offset_cents(442.0, 69).unwrap() - 7.85).abs() < 0.1);
        assert!(frequency_offset_cents(0.0, 69).is_err());
        assert!(frequency_offset_cents(440.0, 128).is_err());
    }

    #[test]
    fn pitch_bend_center_and_extremes_are_correct() {
        assert_eq!(cents_to_pitch_bend(0.0, 2), 8192);
        assert_eq!(cents_to_pitch_bend(200.0, 2), 16_383);
        assert_eq!(cents_to_pitch_bend(-200.0, 2), 0);
        assert_eq!(cents_to_pitch_bend(400.0, 2), 16_383);
        assert_eq!(cents_to_pitch_bend(-400.0, 2), 0);
    }

    #[test]
    fn pitch_bend_bytes_are_seven_bit_lsb_first() {
        assert_eq!(pitch_bend_data_bytes(8192), [0, 64]);
        assert_eq!(pitch_bend_data_bytes(16_383), [127, 127]);
        assert_eq!(pitch_bend_data_bytes(0), [0, 0]);
        assert_eq!(pitch_bend_message(0, 8192), [0xE0, 0, 64]);
        assert_eq!(pitch_bend_message(9, 16_383), [0xE9, 127, 127]);
    }

    #[test]
    fn pitch_bend_is_channel_specific() {
        let config = MidiOutputConfig {
            channel: 10,
            ..MidiOutputConfig::default()
        };
        assert_eq!(0xE0 | config.channel_nibble(), 0xE9);
    }

    #[test]
    fn rejects_invalid_data_bytes() {
        assert!(validate_data_byte(128, "note").is_err());
        assert!(validate_data_byte(127, "note").is_ok());
        assert!(validate_data_byte(0, "note").is_ok());
        assert_eq!(confidence_to_velocity(f32::NAN), 1);
    }
}
