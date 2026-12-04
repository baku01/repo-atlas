use thiserror::Error;

/// Error type shared by every fallible operation in the core crate.
///
/// It is `Clone` so that the UI can keep it in view state and render it.
#[derive(Debug, Clone, Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("authentication required or token rejected: {0}")]
    Unauthorized(String),
    #[error("API rate limit exceeded ({0}). Add an access token in Settings to raise the limit.")]
    RateLimited(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
    #[error("unexpected response: {0}")]
    Parse(String),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Error::Io(value.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        Error::Parse(value.to_string())
    }
}
