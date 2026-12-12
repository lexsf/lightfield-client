use std::{collections::BTreeMap, time::Duration};

/// An allowlist of response metadata. No request headers or raw response body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseMetadata {
    pub status: u16,
    pub request_id: Option<String>,
    /// Uninterpreted header: scheduling and retry policy belong to the caller.
    pub retry_after: Option<String>,
    pub rate_limits: BTreeMap<String, String>,
    pub elapsed: Duration,
}

/// Structured service error, with the supplied credential redacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub kind: String,
    pub code: Option<String>,
    pub param: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportErrorKind {
    Timeout,
    Connection,
    Other,
}

/// Errors contain neither a raw HTTP error nor a response body.
/// Transport failure/cancellation is NOT evidence of rollback.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("invalid client configuration: {message}")]
    Configuration { message: &'static str },
    #[error("invalid request: {message}")]
    InvalidRequest { message: String },
    #[error("HTTP transport failed ({kind:?}); remote outcome may be unknown")]
    Transport { kind: TransportErrorKind },
    #[error("HTTP response body could not be read ({kind:?}); remote outcome may be unknown")]
    ResponseBody {
        kind: TransportErrorKind,
        metadata: ResponseMetadata,
    },
    #[error("invalid API response: {message}")]
    Decode {
        message: &'static str,
        metadata: ResponseMetadata,
    },
    #[error("Lightfield HTTP {}: {}", metadata.status, error.message)]
    Api {
        error: Box<ApiError>,
        metadata: ResponseMetadata,
    },
    #[error("request cancelled; cancellation does not establish the remote outcome")]
    Cancelled { metadata: Option<ResponseMetadata> },
    #[error("API response exceeded the configured byte limit")]
    ResponseTooLarge { metadata: ResponseMetadata },
}

impl ClientError {
    pub fn metadata(&self) -> Option<&ResponseMetadata> {
        match self {
            Self::Decode { metadata, .. }
            | Self::Api { metadata, .. }
            | Self::ResponseTooLarge { metadata }
            | Self::ResponseBody { metadata, .. } => Some(metadata),
            Self::Cancelled { metadata } => metadata.as_ref(),
            _ => None,
        }
    }
}
