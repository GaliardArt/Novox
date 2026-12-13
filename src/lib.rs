//! NOVOX application foundation.
//!
//! The crate is split by responsibility. Real-time audio and MIDI
//! implementations will be introduced in their dedicated project phases.

pub mod app;
pub mod audio;
pub mod config;
pub mod dsp;
pub mod error;
pub mod midi;
pub mod pitch;
pub mod presets;
pub mod runtime;
pub mod tracking;

pub use error::{NovoxError, NovoxResult};

/// Current application version, sourced from Cargo package metadata.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_version_is_available() {
        assert_eq!(VERSION, "0.1.0");
    }
}
