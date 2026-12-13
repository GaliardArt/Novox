//! Temporal note tracking, pitch smoothing and stable Note On/Off events.
//!
//! This module runs on the analysis worker, never in the audio callback. It
//! consumes YIN estimates and emits at most two events per frame (NoteOff then
//! NoteOn on a confirmed transition). All per-frame storage is stack-owned.

use crate::pitch::PitchEstimate;
use crate::{NovoxError, NovoxResult};

/// Configuration for temporal note stabilization.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteTrackerConfig {
    /// Minimum YIN confidence accepted by the tracker.
    pub min_confidence: f32,
    /// Consecutive valid frames required before the first NoteOn.
    pub attack_frames: u16,
    /// Consecutive unvoiced/low-confidence frames before NoteOff.
    pub release_frames: u16,
    /// Consecutive frames of a different note required to switch notes.
    pub transition_frames: u16,
    /// EMA coefficient applied to log-frequency (0 < alpha <= 1).
    pub frequency_smoothing: f32,
    /// Ignore frequency changes smaller than this many cents.
    pub deadband_cents: f32,
}

impl Default for NoteTrackerConfig {
    fn default() -> Self {
        Self {
            min_confidence: 0.65,
            attack_frames: 2,
            release_frames: 3,
            transition_frames: 2,
            frequency_smoothing: 0.35,
            deadband_cents: 18.0,
        }
    }
}

impl NoteTrackerConfig {
    pub fn validate(self) -> NovoxResult<()> {
        if !self.min_confidence.is_finite()
            || !(0.0..=1.0).contains(&self.min_confidence)
            || self.attack_frames == 0
            || self.release_frames == 0
            || self.transition_frames == 0
            || !self.frequency_smoothing.is_finite()
            || !(0.0..=1.0).contains(&self.frequency_smoothing)
            || self.frequency_smoothing == 0.0
            || !self.deadband_cents.is_finite()
            || !(0.0..=100.0).contains(&self.deadband_cents)
        {
            return Err(NovoxError::InvalidConfiguration(
                "invalid note-tracker confidence, frame counts, smoothing or deadband".into(),
            ));
        }
        Ok(())
    }
}

/// A stable note lifecycle event. MIDI byte encoding/transport belongs to Part 5.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteEvent {
    NoteOn {
        note: u8,
        frequency_hz: f32,
        confidence: f32,
    },
    NoteOff {
        note: u8,
    },
}

/// Fixed-capacity event result; processing a frame never allocates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TrackingEvents {
    events: [Option<NoteEvent>; 2],
    len: u8,
}

impl TrackingEvents {
    fn push(&mut self, event: NoteEvent) {
        if usize::from(self.len) < self.events.len() {
            self.events[usize::from(self.len)] = Some(event);
            self.len += 1;
        }
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, index: usize) -> Option<NoteEvent> {
        if index < self.len() {
            self.events[index]
        } else {
            None
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = NoteEvent> + '_ {
        self.events[..self.len()].iter().filter_map(|event| *event)
    }
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    note: u8,
    frequency_hz: f32,
    confidence: f32,
    frames: u16,
}

/// Monophonic note tracker with attack/release, transition hysteresis and smoothing.
pub struct NoteTracker {
    config: NoteTrackerConfig,
    active_note: Option<u8>,
    smoothed_frequency_hz: Option<f32>,
    active_confidence: f32,
    candidate: Option<Candidate>,
    unvoiced_frames: u16,
}

impl NoteTracker {
    pub fn new(config: NoteTrackerConfig) -> NovoxResult<Self> {
        config.validate()?;
        Ok(Self {
            config,
            active_note: None,
            smoothed_frequency_hz: None,
            active_confidence: 0.0,
            candidate: None,
            unvoiced_frames: 0,
        })
    }

    /// Consume one pitch frame. None and estimates below min_confidence count as
    /// unvoiced frames. A confirmed pitch change emits NoteOff before NoteOn.
    pub fn process(&mut self, estimate: Option<PitchEstimate>) -> TrackingEvents {
        let mut events = TrackingEvents::default();
        let accepted = estimate.filter(|value| {
            value.frequency_hz.is_finite()
                && value.frequency_hz > 0.0
                && value.confidence.is_finite()
                && value.confidence >= self.config.min_confidence
        });

        let Some(pitch) = accepted else {
            self.candidate = None;
            self.unvoiced_frames = self.unvoiced_frames.saturating_add(1);
            if self.active_note.is_some() && self.unvoiced_frames >= self.config.release_frames {
                self.stop_active(&mut events);
            }
            return events;
        };

        self.unvoiced_frames = 0;
        let note = pitch.pitch.midi_note;

        match self.active_note {
            None => {
                self.observe_candidate(note, pitch.frequency_hz, pitch.confidence);
                if self
                    .candidate
                    .is_some_and(|candidate| candidate.frames >= self.config.attack_frames)
                {
                    let candidate = self.candidate.take().expect("candidate checked");
                    self.start_active(candidate, &mut events);
                }
            }
            Some(active) if active == note => {
                self.candidate = None;
                self.update_active_pitch(pitch.frequency_hz, pitch.confidence);
            }
            Some(_) => {
                self.observe_candidate(note, pitch.frequency_hz, pitch.confidence);
                if self
                    .candidate
                    .is_some_and(|candidate| candidate.frames >= self.config.transition_frames)
                {
                    let candidate = self.candidate.take().expect("candidate checked");
                    self.stop_active(&mut events);
                    self.start_active(candidate, &mut events);
                }
            }
        }

        events
    }

    pub fn active_note(&self) -> Option<u8> {
        self.active_note
    }

    pub fn smoothed_frequency_hz(&self) -> Option<f32> {
        self.smoothed_frequency_hz
    }

    pub fn active_confidence(&self) -> f32 {
        self.active_confidence
    }

    pub fn is_active(&self) -> bool {
        self.active_note.is_some()
    }

    pub fn reset(&mut self) -> TrackingEvents {
        let mut events = TrackingEvents::default();
        self.stop_active(&mut events);
        self.candidate = None;
        self.unvoiced_frames = 0;
        events
    }

    pub fn config(&self) -> NoteTrackerConfig {
        self.config
    }

    fn observe_candidate(&mut self, note: u8, frequency_hz: f32, confidence: f32) {
        match self.candidate {
            Some(mut candidate) if candidate.note == note => {
                candidate.frequency_hz = smooth_frequency(
                    candidate.frequency_hz,
                    frequency_hz,
                    self.config.frequency_smoothing,
                    self.config.deadband_cents,
                );
                candidate.confidence = confidence;
                candidate.frames = candidate.frames.saturating_add(1);
                self.candidate = Some(candidate);
            }
            _ => {
                self.candidate = Some(Candidate {
                    note,
                    frequency_hz,
                    confidence,
                    frames: 1,
                });
            }
        }
    }

    fn update_active_pitch(&mut self, frequency_hz: f32, confidence: f32) {
        if let Some(current) = self.smoothed_frequency_hz {
            self.smoothed_frequency_hz = Some(smooth_frequency(
                current,
                frequency_hz,
                self.config.frequency_smoothing,
                self.config.deadband_cents,
            ));
        } else {
            self.smoothed_frequency_hz = Some(frequency_hz);
        }
        self.active_confidence = confidence;
    }

    fn start_active(&mut self, candidate: Candidate, events: &mut TrackingEvents) {
        self.active_note = Some(candidate.note);
        self.smoothed_frequency_hz = Some(candidate.frequency_hz);
        self.active_confidence = candidate.confidence;
        self.unvoiced_frames = 0;
        events.push(NoteEvent::NoteOn {
            note: candidate.note,
            frequency_hz: candidate.frequency_hz,
            confidence: candidate.confidence,
        });
    }

    fn stop_active(&mut self, events: &mut TrackingEvents) {
        if let Some(note) = self.active_note.take() {
            events.push(NoteEvent::NoteOff { note });
        }
        self.smoothed_frequency_hz = None;
        self.active_confidence = 0.0;
    }
}

fn smooth_frequency(current: f32, next: f32, alpha: f32, deadband_cents: f32) -> f32 {
    if !current.is_finite() || current <= 0.0 {
        return next;
    }
    if !next.is_finite() || next <= 0.0 {
        return current;
    }
    let cents = (1200.0 * (next / current).log2()).abs();
    if cents <= deadband_cents {
        return current;
    }
    (current.ln() + alpha * (next.ln() - current.ln())).exp()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::{MusicalPitch, frequency_to_midi};

    fn estimate(frequency_hz: f32, confidence: f32) -> PitchEstimate {
        PitchEstimate {
            frequency_hz,
            confidence,
            pitch: frequency_to_midi(frequency_hz).unwrap(),
        }
    }

    fn tracker() -> NoteTracker {
        NoteTracker::new(NoteTrackerConfig::default()).unwrap()
    }

    #[test]
    fn requires_attack_frames_before_note_on() {
        let mut tracker = tracker();
        assert!(tracker.process(Some(estimate(440.0, 0.95))).is_empty());
        let events = tracker.process(Some(estimate(440.0, 0.95)));
        assert_eq!(events.len(), 1);
        assert_eq!(
            events.get(0),
            Some(NoteEvent::NoteOn {
                note: 69,
                frequency_hz: 440.0,
                confidence: 0.95
            })
        );
        assert_eq!(tracker.active_note(), Some(69));
    }

    #[test]
    fn ignores_low_confidence_and_releases_after_configured_frames() {
        let mut tracker = tracker();
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        assert!(tracker.process(Some(estimate(440.0, 0.2))).is_empty());
        assert!(tracker.process(None).is_empty());
        let events = tracker.process(None);
        assert_eq!(events.get(0), Some(NoteEvent::NoteOff { note: 69 }));
        assert!(!tracker.is_active());
    }

    #[test]
    fn requires_stable_candidate_before_changing_note() {
        let mut tracker = tracker();
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        assert!(tracker.process(Some(estimate(493.88, 0.95))).is_empty());
        let events = tracker.process(Some(estimate(493.88, 0.95)));
        assert_eq!(events.len(), 2);
        assert_eq!(events.get(0), Some(NoteEvent::NoteOff { note: 69 }));
        assert!(matches!(
            events.get(1),
            Some(NoteEvent::NoteOn { note: 71, .. })
        ));
        assert_eq!(tracker.active_note(), Some(71));
    }

    #[test]
    fn one_frame_note_jitter_does_not_change_active_note() {
        let mut tracker = tracker();
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        assert!(tracker.process(Some(estimate(493.88, 0.95))).is_empty());
        assert_eq!(tracker.active_note(), Some(69));
        assert!(tracker.process(Some(estimate(440.0, 0.95))).is_empty());
        assert_eq!(tracker.active_note(), Some(69));
    }

    #[test]
    fn smooths_frequency_in_log_domain_and_applies_deadband() {
        let mut tracker = tracker();
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(442.0, 0.95)));
        let smoothed = tracker.smoothed_frequency_hz().unwrap();
        assert!(smoothed > 440.0 && smoothed < 442.0);
        tracker.process(Some(estimate(442.5, 0.95)));
        assert_eq!(tracker.smoothed_frequency_hz(), Some(smoothed));
    }

    #[test]
    fn reset_emits_note_off_and_clears_state() {
        let mut tracker = tracker();
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        let events = tracker.reset();
        assert_eq!(events.get(0), Some(NoteEvent::NoteOff { note: 69 }));
        assert_eq!(tracker.active_note(), None);
        assert!(tracker.reset().is_empty());
    }

    #[test]
    fn validates_configuration() {
        assert!(
            NoteTracker::new(NoteTrackerConfig {
                attack_frames: 0,
                ..NoteTrackerConfig::default()
            })
            .is_err()
        );
        assert!(
            NoteTracker::new(NoteTrackerConfig {
                frequency_smoothing: 1.5,
                ..NoteTrackerConfig::default()
            })
            .is_err()
        );
    }

    #[test]
    fn events_are_fixed_capacity_and_iterable() {
        let mut events = TrackingEvents::default();
        events.push(NoteEvent::NoteOff { note: 60 });
        events.push(NoteEvent::NoteOn {
            note: 62,
            frequency_hz: 73.42,
            confidence: 0.9,
        });
        assert_eq!(events.iter().count(), 2);
        assert_eq!(events.get(2), None);
    }

    #[test]
    fn candidate_switches_reset_when_another_note_is_heard() {
        let mut tracker = tracker();
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        tracker.process(Some(estimate(493.88, 0.95)));
        tracker.process(Some(estimate(440.0, 0.95)));
        assert_eq!(tracker.active_note(), Some(69));
        assert!(tracker.process(Some(estimate(493.88, 0.95))).is_empty());
    }

    #[test]
    fn accepts_note_pitch_with_valid_frequency_and_confidence() {
        let pitch = MusicalPitch {
            midi_note: 69,
            note_name: "A",
            octave: 4,
            cents_offset: 0.0,
            fractional_midi_note: 69.0,
        };
        let mut tracker = tracker();
        let estimate = PitchEstimate {
            frequency_hz: 440.0,
            confidence: 0.95,
            pitch,
        };
        tracker.process(Some(estimate));
        assert_eq!(
            tracker.process(Some(estimate)).get(0),
            Some(NoteEvent::NoteOn {
                note: 69,
                frequency_hz: 440.0,
                confidence: 0.95
            })
        );
    }
}
