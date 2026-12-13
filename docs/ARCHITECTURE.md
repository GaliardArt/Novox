# NOVOX Rust Architecture

## Project direction

The Rust rewrite is a clean implementation of NOVOX, not a line-by-line port of
the former C++/JUCE code. The native desktop shell is built with eframe/egui. The C++ implementation remains on dev/C++ as the
reference implementation. All Rust development takes place on dev/Rust.

## Workspace boundaries

| Module | Responsibility | Planned phase |
|---|---|---:|
| app | Application lifecycle and orchestration | 6 |
| audio | Cross-platform device discovery, capture and real-time transport | 2 |
| config | Validated, versioned application settings | 1 |
| dsp | Mono downmix, biquad EQ filters and noise gate | 3 |
| error | Shared error model | 1 |
| midi | Cross-platform MIDI output, device enumeration, channel, Note On/Off and Pitch Bend | 5 |
| pitch | YIN fundamental-frequency estimation and MIDI note conversion | 3 |
| presets | Local preset persistence and migration | 6 |
| tracking | Confidence filtering, temporal stabilization, note transitions, hysteresis, deadband and internal Note On/Off events | 4 |

## Platform policy

Windows x64 and Linux x64 are first-class release targets. Platform-specific
device APIs must remain behind portable module interfaces. CI must compile,
lint and test both targets. Linux builds install ALSA development headers for
CPAL; runtime device availability depends on the host audio system.

## Audio engine constraints

- CPAL owns device enumeration, stream configuration and host callbacks.
- The callback performs no blocking I/O, logging, heap allocation or mutex locking.
- Captured interleaved samples enter a bounded SPSC ring buffer.
- The application worker consumes samples outside the real-time callback.
- Queue overflow and asynchronous backend errors are counted for diagnostics.
- Device selection is by exact device name, with system-default selection available.
- Sample rate, channel count and callback buffer size can be requested and are checked against the device capabilities.
- Input level monitoring exposes peak and RMS measurements on the consumer thread.
- Queue overflow and backend stream errors are exposed through atomic diagnostic counters.
- Unsupported hardware sample formats fail with an explicit error rather than silently producing corrupted audio.

## DSP and pitch detection

- Convert interleaved input to mono on the worker thread before analysis.
- YIN estimates monophonic fundamental frequency with configurable frequency bounds, confidence and silence rejection.
- Frequency estimates are mapped to equal-tempered MIDI note numbers, note names, octaves and cents offsets.
- Biquad low-pass, high-pass and peaking EQ filters are stateful and allocation-free while processing blocks.
- The noise gate uses a smoothed level detector, hysteresis and attack/release timing to attenuate low-level background noise without hard switching.
- DSP scratch storage is allocated before frame processing; these algorithms do not run in the real-time audio callback.

## Note tracking and temporal stability

- The tracker consumes pitch estimates on the analysis worker and rejects invalid frequencies and estimates below its confidence threshold.
- Initial Note On requires a configurable number of consecutive valid frames (attack).
- Note Off requires a configurable number of consecutive unvoiced/low-confidence frames (release), preventing brief dropouts from cutting notes.
- A different note must persist for a configurable number of frames before a transition is accepted. A confirmed transition emits NoteOff for the previous note followed by NoteOn for the new note.
- Frequency is smoothed in the logarithmic domain, which is perceptually aligned with musical pitch. A cents-based deadband ignores small fluctuations.
- Event storage has fixed capacity for the maximum two events emitted by one frame; processing does not allocate.
- Reset clears tracking state and emits NoteOff if a note was active.
- These are internal note lifecycle events, not MIDI bytes or device output. MIDI encoding, routing and Pitch Bend belong to Part 5.

## MIDI output and routing

- The `midir` backend provides native MIDI output through ALSA on Linux and WinMM on Windows.
- MIDI output ports are enumerated with their current names and indices. The selected destination is connected explicitly; missing indices and backend failures are returned as errors.
- `MidiRouter` sends channel-aware Note On and Note Off messages, translating tracker confidence into note velocity.
- Pitch Bend is encoded as a 14-bit value with the center at 8192, LSB before MSB, and a configurable range from 1 to 12 semitones.
- On connection, NOVOX configures the destination's Pitch Bend Sensitivity through RPN 0,0, then nulls the RPN selection.
- Frequency-relative Pitch Bend is calculated against a reference MIDI note. The host/instrument must use the same configured bend range for correct tuning.
- MIDI CC 123 (All Notes Off) and Pitch Bend reset are available for recovery and note cleanup.
- MIDI messages are dispatched from a dedicated worker, never from the CPAL audio callback. Device enumeration and connection setup are also outside the callback.
- Unit tests validate byte encoding, channel mapping, 14-bit bend boundaries and configuration without requiring physical MIDI hardware.

## Desktop interface (Part 6)

- The native shell uses eframe/egui and supports Windows x64 and Linux x64.
- A centralized dark slate palette defines the base background, cards, elevated surfaces, text hierarchy, subtle borders and accent color.
- Navigation separates overview, audio settings, MIDI settings and quick profiles.
- Audio and MIDI pages discover host devices on demand and expose validated sample rate, buffer, channel, MIDI channel and Pitch Bend settings.
- Preferences are persisted locally through eframe storage using serde; no account or cloud service is required.
- The UI explicitly distinguishes available devices from an active stream or MIDI connection. Live audio-to-MIDI orchestration is Part 7.
- UI work, device discovery and settings persistence remain outside the real-time audio callback.

## Engineering constraints

- Keep blocking work, allocation-heavy work and UI work out of the audio callback.
- Audio capture and MIDI dispatch must have explicit ownership and thread boundaries.
- Use bounded, preallocated data paths for real-time communication.
- Keep DSP and tracking logic deterministic and independently testable.
- Validate persisted settings at load boundaries and version the configuration schema.
- Do not silently swallow device, audio, MIDI or persistence errors.
- Preserve offline-first behavior; normal operation must not depend on a cloud service.

## Build and quality gates

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

GitHub Actions runs formatting, linting, tests and native release builds on
both Ubuntu Linux x64 and Windows x64 for pushes and pull requests targeting
dev/Rust. Each platform publishes its native executable as a workflow artifact.
