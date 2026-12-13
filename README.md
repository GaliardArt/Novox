# NOVOX

### YOUR VOICE. YOUR INSTRUMENT.

**A real-time vocal-to-MIDI instrument for expressive music creation.**

NOVOX is being rebuilt in Rust as a native, offline-first desktop instrument.
It will transform a monophonic vocal performance into MIDI notes and expressive
Pitch Bend for virtual instruments, DAWs and music workflows.

## Supported platforms

- Windows 10/11 x64
- Linux x64 (including Fedora and Ubuntu-based distributions)

Both platforms are first-class targets and are built and tested independently
through GitHub Actions.

## Rust rewrite status

The complete rewrite is planned as seven development phases. The initial
foundation is being established on the dedicated dev/Rust branch. The former
C++ implementation remains preserved on dev/C++.

| Phase | Scope |
|---:|---|
| 1 | Rust foundation, module boundaries, configuration, errors and CI |
| 2 | Cross-platform audio engine, device capture, stream configuration and input metering |
| 3 | Mono DSP, EQ, noise gate, YIN pitch detection and musical note conversion |
| 4 | Temporal note tracking, confidence filtering, frequency smoothing, deadband, hysteresis and stable Note On/Off events |
| 5 | Cross-platform MIDI output, Note On/Off, velocity, Pitch Bend and device routing |
| 6 | Native desktop interface, settings, device discovery and quick profiles |
| 7 | Integration, regression testing, packaging and NOVOX 1.0 |

The Rust desktop application uses eframe/egui with a custom slate-dark theme, responsive navigation, audio/MIDI device discovery, editable stream and MIDI settings, quick profiles, and local preference persistence. The interface is introduced in Part 6; the live audio-analysis-to-MIDI runtime is connected in Part 7.

The Part 4 tracking API is exposed from `novox::tracking` through `NoteTracker`, `NoteTrackerConfig`, `NoteEvent` and `TrackingEvents`. Part 5 exposes native MIDI output through `novox::midi::MidiRouter`, using ALSA on Linux and WinMM on Windows. The MIDI connection must run on a worker thread, not in the audio callback.\n\nSee docs/ARCHITECTURE.md for technical boundaries and engineering constraints.

## Development requirements

- Rust stable (edition 2024)
- Cargo
- Git
- Linux: ALSA development headers and pkg-config

## Build and test

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

GitHub Actions is the canonical build and validation environment. Every push
and pull request to dev/Rust is checked on Linux x64 and Windows x64. Each
successful platform build publishes its native executable as an artifact.

## Design principles

- Local processing: no account or cloud processing required.
- Real-time safety: bounded audio callback work and explicit worker boundaries.
- Deterministic core: DSP, pitch and tracking logic remain independently testable.
- Clear ownership: each subsystem has a defined module boundary.
- Versioned local data: settings and presets can evolve without silently
  breaking user configurations.

## Project branches

- dev/Rust: active Rust rewrite.
- dev/C++: preserved C++ reference implementation.

---

**NOVOX** — *Your voice. Translated into musical control.*
