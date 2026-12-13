# NOVOX

### YOUR VOICE. YOUR INSTRUMENT.

**A real-time vocal-to-MIDI instrument for expressive music creation.**

NOVOX is being rebuilt in Rust as a native, offline-first desktop instrument.
It will transform a monophonic vocal performance into MIDI notes and expressive
Pitch Bend for virtual instruments, DAWs and music workflows.

## Rust rewrite status

The complete rewrite is planned as seven development phases. The initial
foundation is being established on the dedicated `dev/Rust` branch. The former
C++ implementation remains preserved on `dev/C++`.

| Phase | Scope |
|---:|---|
| 1 | Rust foundation, module boundaries, configuration, errors and CI |
| 2 | Audio engine and device capture |
| 3 | DSP and fundamental-pitch detection |
| 4 | Note tracking and temporal stability |
| 5 | MIDI routing, Note On/Off and Pitch Bend |
| 6 | Desktop interface, settings and presets |
| 7 | Integration, regression testing, packaging and NOVOX 1.0 |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for technical boundaries
and engineering constraints.

## Development requirements

- Rust stable (edition 2024)
- Cargo
- Git

## Build and test

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

On Windows, the same Cargo commands build the native Windows executable.
GitHub Actions is the canonical build and validation environment for this
branch; the Windows x64 build artifact is attached to successful workflow runs.

## Design principles

- Local processing: no account or cloud processing required.
- Real-time safety: bounded audio callback work and explicit worker boundaries.
- Deterministic core: DSP, pitch and tracking logic remain independently testable.
- Clear ownership: each subsystem has a defined module boundary.
- Versioned local data: settings and presets can evolve without silently
  breaking user configurations.

## Project branches

- `dev/Rust`: active Rust rewrite.
- `dev/C++`: preserved C++ reference implementation.

---

**NOVOX** — *Your voice. Translated into musical control.*
