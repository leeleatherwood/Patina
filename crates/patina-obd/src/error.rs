//! What went wrong talking to a controller.

use std::fmt;

use patina_transport::TransportError;

use crate::nrc;

/// What went wrong talking to the ECU.
#[derive(Debug)]
pub enum Error {
    /// The transport (adapter / channel) failed.
    Transport(TransportError),
    /// No (complete) response arrived in time.
    Timeout,
    /// The ECU returned a negative response (service, code).
    Negative { service: u8, code: u8 },
    /// The response did not follow the protocol.
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<TransportError> for Error {
    fn from(e: TransportError) -> Self {
        Error::Transport(e)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Transport(e) => write!(f, "transport: {e}"),
            Error::Timeout => write!(f, "no response from the ECU"),
            Error::Negative { service, code } => {
                write!(f, "ECU refused service {service:#04x}: {}", nrc(*code))
            }
            Error::Protocol(m) => write!(f, "protocol error: {m}"),
        }
    }
}

impl std::error::Error for Error {}
