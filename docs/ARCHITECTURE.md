# NOVOX Rust Architecture

## Project direction

The Rust rewrite is a clean native implementation of NOVOX. The former C++/JUCE
implementation remains preserved on `dev/C++`; all Rust development takes place
on `dev/Rust`. The desktop shell uses eframe/egui.

## Module boundaries

| Module | Responsibility | Phase |
|---|---|---:|
| app | Native desktop UI, settings and runtime controls | 6–7 |
| audio | Cross-platform device discovery, CPAL capture and bounded sample transport | 2 |
| config | Validated, versioned application settings | 1 |
| dsp | Mono downmix, biquad filters and noise gate | 3 |
| error | Shared error model | 1 |
| midi | Native MIDI output, device enumeration, Note On/Off and Pitch Bend | 5 |
| pitch | YIN fundamental-frequency estimation and musical note conversion | 3 |
| presets | Built-in quick profiles and local preference integration | 6 |
| runtime | Worker lifecycle and end-to-end audio/DSP/tracking/MIDI orchestration | 7 |
| tracking | Confidence filtering, temporal stabilization, note transitions and hysteresis | 4 |

## Platform policy

Windows x64 and Linux x64 are first-class targets. Platform-specific device APIs
remain behind portable module interfaces. CI compiles, lints, tests and builds
release executables for both targets. Linux CI installs ALSA development headers;
runtime device availability depends on the host audio system.

## End-to-end runtime (Part 7)

- `RuntimeController` owns a dedicated worker thread and communicates with the
  UI through a command channel and a read-only status snapshot.
- Start validates the application configuration, connects the selected MIDI
  destination and opens the requested CPAL input stream.
- Audio capture uses a bounded SPSC ring buffer. The CPAL callback performs
  sample conversion, bounded queue writes and atomic counter updates only.
- If the selected buffer size is rejected, the runtime retries with the device
  default buffer. If the requested channel layout is rejected, it retries with
  the device's default channel layout while retaining the requested sample rate.
- The worker reads complete analysis frames, measures input levels, downmixes
  interleaved audio, applies the noise gate and filters, and runs YIN pitch
  estimation.
- `NoteTracker` stabilizes pitch and emits Note On/Off events. `MidiRouter`
  forwards those events and sends frequency-relative Pitch Bend on the configured
  channel.
- The worker publishes note, frequency, confidence, peak/RMS levels, dropped
  sample count and stream-error count for the UI. The UI never touches the
  audio callback or MIDI connection.
- Stop, worker shutdown and processing failures release the capture stream and
  MIDI connection. MIDI connection cleanup sends All Notes Off and resets Pitch
  Bend to center.

## Audio engine constraints

- CPAL owns device enumeration, stream configuration and host callbacks.
- The callback performs no blocking I/O, logging, heap allocation, DSP, MIDI I/O
  or mutex locking.
- Captured interleaved samples enter a bounded SPSC ring buffer.
- The application worker consumes samples and calculates meters outside the
  real-time callback.
- Queue overflow and asynchronous backend errors are counted for diagnostics.
- Device selection is by exact device name, with system-default selection
  available.
- Unsupported sample formats and unsupported sample rates return explicit
  errors rather than silently producing corrupted audio.

## DSP and pitch detection

- Interleaved input is converted to mono on the worker thread.
- YIN estimates monophonic fundamental frequency with configurable frequency
  bounds, confidence and silence rejection.
- Frequency estimates are mapped to equal-tempered MIDI notes, note names,
  octaves and cents offsets.
- Biquad low-pass, high-pass and peaking EQ filters are stateful and allocation-
  free while processing blocks.
- The noise gate uses a smoothed level detector, hysteresis and attack/release
  timing to attenuate low-level background noise.
- DSP scratch storage is allocated before frame processing; these algorithms
  never run in the real-time audio callback.

## Note tracking

- The tracker rejects invalid frequencies and estimates below its confidence
  threshold.
- Initial Note On requires consecutive valid frames (attack).
- Note Off requires consecutive unvoiced/low-confidence frames (release).
- A new note must persist for the configured transition interval. A confirmed
  transition emits NoteOff for the previous note followed by NoteOn for the new
  note.
- Frequency is smoothed in the logarithmic domain; a cents-based deadband ignores
  small fluctuations.
- Event storage has fixed capacity for the maximum two events emitted by one
  frame. Processing does not allocate.
- Reset clears tracking state and emits NoteOff if a note was active.

## MIDI output and routing

- `midir` provides native MIDI output through ALSA on Linux and WinMM on Windows.
- MIDI output ports are enumerated by their current names and indices. The
  selected destination is connected explicitly.
- `MidiRouter` sends channel-aware Note On/Off messages and maps tracker
  confidence to note velocity.
- Pitch Bend uses a 14-bit value centered at 8192 and a configurable range of
  1–12 semitones. RPN 0,0 configures bend sensitivity when connecting.
- Frequency-relative Pitch Bend is calculated against the active MIDI note.
- MIDI CC 123 (All Notes Off) and Pitch Bend reset are sent during connection
  cleanup.
- MIDI dispatch and device setup are worker-thread operations, never CPAL
  callback work.

## Desktop interface

- The native UI uses eframe/egui and supports Windows x64 and Linux x64.
- A centralized slate-dark palette defines background, cards, elevated
  surfaces, text hierarchy, subtle borders and accent color.
- Navigation separates overview, audio settings, MIDI settings and quick
  profiles.
- The overview exposes Start/Stop controls and live note, frequency, confidence,
  peak/RMS meter and device/runtime status.
- Preferences are persisted locally through eframe storage; no account or cloud
  service is required.

## Regression tests and release packaging

- Unit tests cover configuration validation, audio-level measurement, DSP,
  YIN estimation, musical pitch conversion, note tracking, MIDI message encoding,
  Pitch Bend boundaries and runtime frame sizing.
- A synthetic A4 integration test sends deterministic 440 Hz audio through the
  integrated pitch processor and note tracker and verifies stable MIDI note 69.
- CI runs rustfmt, Clippy, all tests and optimized release builds on Windows x64
  and Linux x64. Both platform executables are uploaded as workflow artifacts.
- Tagged releases package the Windows executable as ZIP and the Linux
  executable as TAR.GZ, with README, quick-start/architecture documentation and
  SHA-256 checksums.
- Physical microphones, drivers, MIDI devices and DAW routing still require a
  real-device smoke test; CI cannot certify host hardware.

## Engineering constraints

- Keep blocking work, allocation-heavy work and UI work out of the audio callback.
- Audio capture and MIDI dispatch have explicit ownership and thread boundaries.
- Use bounded, preallocated data paths for real-time communication.
- Keep DSP and tracking deterministic and independently testable.
- Validate persisted settings at load boundaries and version the configuration schema.
- Do not silently swallow device, audio, MIDI or persistence errors.
- Preserve offline-first behavior; normal operation must not depend on a cloud service.

## Build and quality gates

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
```
