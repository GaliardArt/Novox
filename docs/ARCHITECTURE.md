# NOVOX Rust Architecture

## Project direction

The Rust rewrite is a clean implementation of NOVOX, not a line-by-line port of
the former C++/JUCE code. The C++ implementation remains on `dev/C++` as the
reference implementation. All Rust development takes place on `dev/Rust`.

## Workspace boundaries

The initial crate is intentionally dependency-light. External audio, MIDI and
GUI libraries will be introduced in the phases that implement those systems.

| Module | Responsibility | Planned phase |
|---|---|---:|
| `app` | Application lifecycle and orchestration | 6 |
| `audio` | Device discovery, capture and real-time audio transport | 2 |
| `config` | Validated, versioned application settings | 1 |
| `dsp` | EQ, gating and noise-reduction primitives | 3 |
| `error` | Shared error model | 1 |
| `midi` | MIDI output, channel and Pitch Bend | 5 |
| `pitch` | Fundamental-frequency estimation and note conversion | 3 |
| `presets` | Local preset persistence and migration | 6 |
| `tracking` | Note transitions, hysteresis and stabilization | 4 |

## Engineering constraints

- Keep blocking work, allocation-heavy work and UI work out of the audio callback.
- Audio capture and MIDI dispatch must have explicit ownership and thread boundaries.
- Use bounded, preallocated data paths for real-time communication.
- Keep DSP and tracking logic deterministic and independently testable.
- Validate persisted settings at load boundaries and version the configuration schema.
- Do not silently swallow device, audio, MIDI or persistence errors.
- Preserve offline-first behavior; normal operation must not depend on a cloud service.

## Build and quality gates

The canonical validation commands are:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

GitHub Actions runs formatting, linting and tests on Linux and compiles the
Windows x64 application on every push and pull request targeting `dev/Rust`.
