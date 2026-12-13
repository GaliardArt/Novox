//! End-to-end audio-to-MIDI runtime orchestration.
//!
//! The worker owns CPAL capture, DSP, note tracking and the MIDI connection.
//! The CPAL callback remains limited to conversion, bounded queue writes and
//! atomic counters. UI code communicates with this worker through commands and
//! reads a small snapshot protected by a mutex that is never used by callbacks.

use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crate::{
    NovoxError, NovoxResult,
    audio::{AudioCapture, AudioCaptureOptions, AudioLevel},
    config::AppConfig,
    midi::{MidiOutputConfig, MidiRouter},
    pitch::{PitchProcessor, PitchProcessorConfig, YinConfig, frequency_to_midi},
    tracking::{NoteTracker, NoteTrackerConfig},
};

const MIN_ANALYSIS_FREQUENCY_HZ: f32 = 55.0;
const QUEUE_CAPACITY_FRAMES: usize = 16_384;

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeSnapshot {
    pub running: bool,
    pub status: String,
    pub error: Option<String>,
    pub current_note: Option<String>,
    pub frequency_hz: Option<f32>,
    pub confidence: f32,
    pub peak: f32,
    pub rms: f32,
    pub dropped_samples: u64,
    pub stream_errors: u64,
    pub audio_device: Option<String>,
    pub midi_device: Option<String>,
}

impl Default for RuntimeSnapshot {
    fn default() -> Self {
        Self {
            running: false,
            status: "Pronto para iniciar".into(),
            error: None,
            current_note: None,
            frequency_hz: None,
            confidence: 0.0,
            peak: 0.0,
            rms: 0.0,
            dropped_samples: 0,
            stream_errors: 0,
            audio_device: None,
            midi_device: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeStartConfig {
    pub app: AppConfig,
    pub audio_device: Option<String>,
    pub midi_port_index: usize,
}

enum RuntimeCommand {
    Start(RuntimeStartConfig),
    Stop,
    Shutdown,
}

/// Thread-safe controller for the real-time processing worker.
pub struct RuntimeController {
    sender: Sender<RuntimeCommand>,
    snapshot: Arc<Mutex<RuntimeSnapshot>>,
    worker: Option<JoinHandle<()>>,
}

impl RuntimeController {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        let snapshot = Arc::new(Mutex::new(RuntimeSnapshot::default()));
        let worker_snapshot = Arc::clone(&snapshot);
        let worker = thread::Builder::new()
            .name("novox-audio-midi".into())
            .spawn(move || worker_loop(receiver, worker_snapshot))
            .expect("NOVOX worker thread could not be created");

        Self {
            sender,
            snapshot,
            worker: Some(worker),
        }
    }

    pub fn start(&self, config: RuntimeStartConfig) -> NovoxResult<()> {
        config.app.validate()?;
        self.set_status("Iniciando áudio e MIDI...");
        self.sender
            .send(RuntimeCommand::Start(config))
            .map_err(|_| NovoxError::OperationFailed("NOVOX worker thread is not available".into()))
    }

    pub fn stop(&self) -> NovoxResult<()> {
        self.sender
            .send(RuntimeCommand::Stop)
            .map_err(|_| NovoxError::OperationFailed("NOVOX worker thread is not available".into()))
    }

    pub fn snapshot(&self) -> RuntimeSnapshot {
        self.snapshot
            .lock()
            .map(|snapshot| snapshot.clone())
            .unwrap_or_default()
    }

    fn set_status(&self, status: &str) {
        if let Ok(mut snapshot) = self.snapshot.lock() {
            snapshot.status = status.into();
            snapshot.error = None;
        }
    }
}

impl Default for RuntimeController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RuntimeController {
    fn drop(&mut self) {
        let _ = self.sender.send(RuntimeCommand::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct ActiveSession {
    capture: AudioCapture,
    processor: PitchProcessor,
    tracker: NoteTracker,
    midi: MidiRouter,
    interleaved: Vec<f32>,
    filled_samples: usize,
}

impl ActiveSession {
    fn start(
        config: RuntimeStartConfig,
        snapshot: &Arc<Mutex<RuntimeSnapshot>>,
    ) -> NovoxResult<Self> {
        let midi = MidiRouter::connect(
            "NOVOX",
            config.midi_port_index,
            MidiOutputConfig::from(config.app.midi.clone()),
        )?;

        let requested_audio = AudioCaptureOptions {
            sample_rate_hz: Some(config.app.audio.sample_rate_hz),
            input_channels: Some(config.app.audio.input_channels),
            buffer_size_frames: Some(config.app.audio.buffer_size_frames),
            queue_capacity_frames: QUEUE_CAPACITY_FRAMES,
        };
        let capture = match AudioCapture::start_with_options(
            config.audio_device.as_deref(),
            requested_audio.clone(),
        ) {
            Ok(capture) => capture,
            Err(requested_error) => {
                let without_fixed_buffer = AudioCaptureOptions {
                    buffer_size_frames: None,
                    ..requested_audio.clone()
                };
                match AudioCapture::start_with_options(
                    config.audio_device.as_deref(),
                    without_fixed_buffer,
                ) {
                    Ok(capture) => capture,
                    Err(buffer_error) => {
                        let default_channels = AudioCaptureOptions {
                            input_channels: None,
                            buffer_size_frames: None,
                            ..requested_audio
                        };
                        AudioCapture::start_with_options(
                            config.audio_device.as_deref(),
                            default_channels,
                        )
                        .map_err(|channel_error| {
                            NovoxError::OperationFailed(format!(
                                "could not open the selected audio format ({requested_error});                                  retry with the device buffer failed ({buffer_error});                                  retry with the device channel layout failed ({channel_error})"
                            ))
                        })?
                    }
                }
            }
        };

        let sample_rate_hz = capture.sample_rate_hz();
        let channels = capture.channels();
        let frame_capacity = required_frame_capacity(sample_rate_hz, MIN_ANALYSIS_FREQUENCY_HZ);
        let processor = PitchProcessor::new(PitchProcessorConfig {
            yin: YinConfig {
                sample_rate_hz,
                ..YinConfig::default()
            },
            input_channels: channels,
            frame_capacity,
            ..PitchProcessorConfig::default()
        })?;
        let tracker = NoteTracker::new(NoteTrackerConfig::default())?;
        let chunk_samples = frame_capacity
            .checked_mul(usize::from(channels))
            .ok_or_else(|| {
                NovoxError::InvalidConfiguration("audio analysis buffer is too large".into())
            })?;

        if let Ok(mut state) = snapshot.lock() {
            state.running = true;
            state.status = "Capturando áudio · enviando MIDI".into();
            state.error = None;
            state.current_note = None;
            state.frequency_hz = None;
            state.confidence = 0.0;
            state.peak = 0.0;
            state.rms = 0.0;
            state.dropped_samples = 0;
            state.stream_errors = 0;
            state.audio_device = Some(capture.device_name().to_owned());
            state.midi_device = Some(midi.connected_port_name().to_owned());
        }

        Ok(Self {
            capture,
            processor,
            tracker,
            midi,
            interleaved: vec![0.0; chunk_samples],
            filled_samples: 0,
        })
    }

    /// Returns true when a complete analysis frame was processed.
    fn process(&mut self, snapshot: &Arc<Mutex<RuntimeSnapshot>>) -> NovoxResult<bool> {
        let read = self
            .capture
            .read_samples(&mut self.interleaved[self.filled_samples..]);
        if read == 0 {
            thread::sleep(Duration::from_millis(2));
            return Ok(false);
        }
        self.filled_samples += read;
        if self.filled_samples < self.interleaved.len() {
            return Ok(false);
        }

        let level = AudioLevel::measure(&self.interleaved);
        let estimate = self.processor.process_interleaved(&self.interleaved)?;
        let events = self.tracker.process(estimate);
        self.midi.send_tracking_events(&events)?;

        if let (Some(note), Some(frequency)) = (
            self.tracker.active_note(),
            self.tracker.smoothed_frequency_hz(),
        ) {
            self.midi.send_pitch_bend_for_frequency(frequency, note)?;
        } else if !events.is_empty() {
            self.midi.reset_pitch_bend()?;
        }

        if let Ok(mut state) = snapshot.lock() {
            state.running = true;
            state.status = if self.tracker.is_active() {
                "Nota detectada · MIDI ativo".into()
            } else {
                "Ouvindo · aguardando nota".into()
            };
            state.current_note = self
                .tracker
                .smoothed_frequency_hz()
                .and_then(frequency_to_midi)
                .map(|pitch| format!("{}{}", pitch.note_name, pitch.octave));
            state.frequency_hz = self.tracker.smoothed_frequency_hz();
            state.confidence = self.tracker.active_confidence();
            state.peak = level.peak;
            state.rms = level.rms;
            state.dropped_samples = self.capture.dropped_samples();
            state.stream_errors = self.capture.stream_error_count();
        }

        self.filled_samples = 0;
        Ok(true)
    }
}

fn worker_loop(receiver: Receiver<RuntimeCommand>, snapshot: Arc<Mutex<RuntimeSnapshot>>) {
    let mut session: Option<ActiveSession> = None;

    loop {
        if session.is_none() {
            match receiver.recv() {
                Ok(RuntimeCommand::Start(config)) => {
                    match ActiveSession::start(config, &snapshot) {
                        Ok(active) => session = Some(active),
                        Err(error) => set_failure(&snapshot, error.to_string()),
                    }
                }
                Ok(RuntimeCommand::Stop) => set_stopped(&snapshot),
                Ok(RuntimeCommand::Shutdown) | Err(_) => break,
            }
            continue;
        }

        match receiver.try_recv() {
            Ok(RuntimeCommand::Start(config)) => {
                session = None;
                set_stopped(&snapshot);
                match ActiveSession::start(config, &snapshot) {
                    Ok(active) => session = Some(active),
                    Err(error) => set_failure(&snapshot, error.to_string()),
                }
            }
            Ok(RuntimeCommand::Stop) => {
                session = None;
                set_stopped(&snapshot);
            }
            Ok(RuntimeCommand::Shutdown) => break,
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }

        if let Some(active) = session.as_mut()
            && let Err(error) = active.process(&snapshot)
        {
            session = None;
            set_failure(&snapshot, error.to_string());
        }
    }

    drop(session);
    set_stopped(&snapshot);
}

fn set_stopped(snapshot: &Arc<Mutex<RuntimeSnapshot>>) {
    if let Ok(mut state) = snapshot.lock() {
        state.running = false;
        state.status = "Parado".into();
        state.current_note = None;
        state.frequency_hz = None;
        state.confidence = 0.0;
        state.peak = 0.0;
        state.rms = 0.0;
        state.audio_device = None;
        state.midi_device = None;
    }
}

fn set_failure(snapshot: &Arc<Mutex<RuntimeSnapshot>>, error: String) {
    if let Ok(mut state) = snapshot.lock() {
        state.running = false;
        state.status = "Falha ao iniciar ou processar".into();
        state.error = Some(error);
        state.current_note = None;
        state.frequency_hz = None;
        state.confidence = 0.0;
        state.audio_device = None;
        state.midi_device = None;
    }
}

/// YIN needs a little more than two periods of the lowest accepted frequency.
pub fn required_frame_capacity(sample_rate_hz: u32, min_frequency_hz: f32) -> usize {
    if sample_rate_hz == 0 || !min_frequency_hz.is_finite() || min_frequency_hz <= 0.0 {
        return 0;
    }
    let max_tau = (sample_rate_hz as f32 / min_frequency_hz).ceil() as usize;
    max_tau.saturating_mul(2).saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_capacity_covers_two_periods_at_lowest_frequency() {
        assert_eq!(required_frame_capacity(48_000, 55.0), 1_747);
        assert_eq!(required_frame_capacity(96_000, 55.0), 3_493);
    }

    #[test]
    fn frame_capacity_rejects_invalid_inputs() {
        assert_eq!(required_frame_capacity(0, 55.0), 0);
        assert_eq!(required_frame_capacity(48_000, 0.0), 0);
        assert_eq!(required_frame_capacity(48_000, f32::NAN), 0);
    }

    #[test]
    fn runtime_snapshot_starts_in_idle_state() {
        let snapshot = RuntimeSnapshot::default();
        assert!(!snapshot.running);
        assert_eq!(snapshot.status, "Pronto para iniciar");
        assert!(snapshot.current_note.is_none());
    }

    #[test]
    fn synthetic_a440_reaches_stable_note_tracking() {
        let sample_rate_hz = 48_000;
        let frame_capacity = required_frame_capacity(sample_rate_hz, MIN_ANALYSIS_FREQUENCY_HZ);
        let mut processor = PitchProcessor::new(PitchProcessorConfig {
            yin: YinConfig {
                sample_rate_hz,
                ..YinConfig::default()
            },
            input_channels: 1,
            frame_capacity,
            ..PitchProcessorConfig::default()
        })
        .expect("valid synthetic pitch processor");
        let mut tracker =
            NoteTracker::new(NoteTrackerConfig::default()).expect("valid note tracker");
        let mut note_on_seen = false;

        for frame in 0..8 {
            let samples: Vec<f32> = (0..frame_capacity)
                .map(|index| {
                    let absolute_index = frame * frame_capacity + index;
                    let phase = std::f32::consts::TAU
                        * 440.0
                        * absolute_index as f32
                        / sample_rate_hz as f32;
                    phase.sin() * 0.4
                })
                .collect();
            let estimate = processor
                .process_interleaved(&samples)
                .expect("synthetic audio frame should process");
            tracker.process(estimate);
            if tracker.active_note() == Some(69) {
                note_on_seen = true;
                break;
            }
        }

        assert!(note_on_seen, "A4 should become a stable tracked note");
    }
}
