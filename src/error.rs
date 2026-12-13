use std::fmt;

/// Errors shared by NOVOX subsystems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NovoxError {
    InvalidConfiguration(String),
    SubsystemUnavailable(String),
    OperationFailed(String),
}

impl fmt::Display for NovoxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration(message) => write!(f, "invalid configuration: {message}"),
            Self::SubsystemUnavailable(message) => write!(f, "subsystem unavailable: {message}"),
            Self::OperationFailed(message) => write!(f, "operation failed: {message}"),
        }
    }
}

impl std::error::Error for NovoxError {}

pub type NovoxResult<T> = Result<T, NovoxError>;
