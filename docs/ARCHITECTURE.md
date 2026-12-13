# NOVOX Rust Architecture

## Project direction

The Rust rewrite is a clean implementation of NOVOX, not a line-by-line port of
the former C++/JUCE code. The C++ implementation remains on dev/C++ as the
reference implementation. All Rust development takes place on dev/Rust.

## Workspace boundaries

| Module | Responsibility | Planned phase |
|---|---|---:|
| app | Application lifecycle and orchestration | 6 |
| audio | Cross-platform device discovery, capture and real-time transport | 2 |
| config | Validated, versioned application settings | 1 |
| dsp | EQ, gating and noise-reduction primitives | 3 |
| error | Shared error model | 1 |
| midi | Cross-platform MIDI output, channel and Pitch Bend | 5 |
| pitch | Fundamental-frequency estimation and note conversion | 3 |
| presets | Local preset persistence and migration | 6 |
| tracking | Note transitions, hysteresis and stabilization | 4 |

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
