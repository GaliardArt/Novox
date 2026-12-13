# NOVOX

### YOUR VOICE. YOUR INSTRUMENT.

**A real-time vocal-to-MIDI desktop instrument for expressive music creation.**

NOVOX is a native, offline-first desktop application written in Rust. It turns a
monophonic vocal performance into MIDI notes and expressive Pitch Bend for
virtual instruments, DAWs and external MIDI hardware.

## Supported platforms

- Windows 10/11 x64
- Linux x64 (including Fedora and Ubuntu-based distributions)

Both platforms are first-class targets and are built, linted and tested
independently through GitHub Actions.

## Development status

The seven planned development phases are implemented on the dedicated
`dev/Rust` branch. The original C++ implementation remains preserved on
`dev/C++`.

| Phase | Scope | Status |
|---:|---|---|
| 1 | Rust foundation, architecture, configuration and CI | Complete |
| 2 | Cross-platform audio capture, device selection and input diagnostics | Complete |
| 3 | DSP, noise gate, EQ, YIN pitch detection and musical note conversion | Complete |
| 4 | Stable note tracking, smoothing, confidence filtering and Note On/Off lifecycle | Complete |
| 5 | Native MIDI output, velocity, Pitch Bend and device routing | Complete |
| 6 | Native desktop interface, settings, device discovery and quick profiles | Complete |
| 7 | Live audio-to-MIDI integration, regression tests and portable release packaging | Complete |

## Audio-to-MIDI signal path

The runtime is owned by a dedicated worker thread:

1. CPAL captures normalized samples from the selected microphone/input.
2. A bounded SPSC queue transfers samples out of the real-time callback.
3. The worker downmixes channels, applies the noise gate and filters, then runs YIN pitch estimation.
4. The note tracker stabilizes pitch and produces ordered Note On/Off lifecycle events.
5. The MIDI router sends notes, confidence-derived velocity and continuous Pitch Bend to the selected output.

The audio callback does not perform DSP, MIDI I/O, logging, blocking operations or
mutex locking. Stopping the runtime releases the stream and sends MIDI cleanup
(All Notes Off and Pitch Bend center) through the MIDI connection's cleanup path.

## First launch

1. Install a working microphone/audio input and a MIDI destination.
2. Start NOVOX and open **Áudio** to select the input and configure sample rate,
   channel count and buffer size.
3. Open **MIDI** and select the output used by your DAW, virtual MIDI port or
   external instrument.
4. Match the Pitch Bend range in the receiving instrument to NOVOX.
5. Return to **Visão geral** and press **Iniciar**.
6. Sing one sustained note. The detected note, frequency, confidence and input
   level appear in the live monitor.
7. Press **Parar** when finished.

NOVOX tracks one melodic note at a time. It does not separate simultaneous
sung notes or chords. A virtual MIDI endpoint is not bundled; install/configure
one separately if your DAW does not expose an appropriate MIDI destination.

## Build and validation

Rust stable (edition 2024) and Cargo are required for development.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
```

GitHub Actions is the canonical build environment. Every push and pull request
to `dev/Rust` runs formatting, Clippy, all tests and native release builds on
Linux x64 and Windows x64. Each successful run publishes both executables as
downloadable workflow artifacts.

Tagged Rust releases are packaged as a Windows x64 ZIP and a Linux x64 TAR.GZ,
each accompanied by a SHA-256 checksum. The release workflow validates the tag
against the version in `Cargo.toml`.

## Linux runtime dependencies

The Linux binary uses the host audio and desktop libraries. Install the ALSA
runtime library (for example, `alsa-lib` on Fedora or `libasound2` on
Debian/Ubuntu), plus the X11/Wayland and OpenGL runtime libraries provided by
your desktop environment.

## Known limitations and validation notes

- Pitch tracking is monophonic; simultaneous notes/chords are not separated.
- Pitch analysis is block-based and MIDI delivery is asynchronous, not
  sample-accurate.
- MIDI output and device discovery depend on endpoints exposed by the operating
  system. NOVOX does not install virtual MIDI drivers.
- CI validates compilation, static analysis and deterministic signal-processing
  tests. Physical microphone, audio-driver, MIDI-interface and DAW combinations
  still require a real-device smoke test on the target computer.

## Project branches

- `dev/Rust`: active Rust application.
- `dev/C++`: preserved C++ reference implementation.

---

**NOVOX** — *Your voice. Translated into musical control.*
