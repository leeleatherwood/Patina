//! Transport errors.

use std::{fmt, io};

#[derive(Debug)]
pub enum TransportError {
    /// The operating system or the serial driver failed.
    Io(io::Error),
    /// The adapter did not answer in time.
    Timeout(String),
    /// The adapter answered with something we did not expect, or rejected a command.
    Protocol(String),
    /// The adapter, network or operation is not supported (yet, or by design).
    Unsupported(String),
    /// A channel URI could not be understood.
    InvalidUri(String),
    /// The channel is closed.
    Closed,
}

pub type Result<T> = std::result::Result<T, TransportError>;

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::Io(e) => write!(f, "I/O error: {e}"),
            TransportError::Timeout(m) => write!(f, "timeout: {m}"),
            TransportError::Protocol(m) => write!(f, "protocol error: {m}"),
            TransportError::Unsupported(m) => write!(f, "unsupported: {m}"),
            TransportError::InvalidUri(m) => write!(f, "invalid channel URI: {m}"),
            TransportError::Closed => write!(f, "channel is closed"),
        }
    }
}

impl std::error::Error for TransportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TransportError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for TransportError {
    fn from(e: io::Error) -> Self {
        TransportError::Io(e)
    }
}
