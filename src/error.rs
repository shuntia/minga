use thiserror::Error;

/// Errors that can occur when interacting with the Minga API.
#[derive(Error, Debug)]
pub enum Error {
    /// HTTP/transport layer error
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    /// gRPC status error returned by the server
    #[error("gRPC error: status={status}, message={message}")]
    Grpc {
        status: u32,
        message: String,
    },

    /// Firebase authentication failed
    #[error("Authentication failed: {0}")]
    Auth(String),

    /// Protobuf deserialization error
    #[error("Protobuf decode error: {0}")]
    ProtoDecode(String),

    /// Protobuf serialization error
    #[error("Protobuf encode error: {0}")]
    ProtoEncode(String),

    /// No valid auth token available
    #[error("Not authenticated")]
    NotAuthenticated,

    /// Invalid gRPC-web response frame
    #[error("Invalid gRPC-web response frame")]
    InvalidFrame,

    /// Generic error
    #[error("{0}")]
    Other(String),
}

/// Alias for `Result<T, minga::Error>`.
pub type Result<T> = std::result::Result<T, Error>;
