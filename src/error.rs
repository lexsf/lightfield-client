use std::{collections::BTreeMap, time::Duration};

/// An allowlist of response metadata. No request headers or raw response body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseMetadata {
    /// HTTP response status code, including on body or decoding errors.
    pub status: u16,
    /// Request identifier supplied by the service, when available.
    pub request_id: Option<String>,
    /// Uninterpreted header: scheduling and retry policy belong to the caller.
    pub retry_after: Option<String>,
    /// Rate-limit headers as received, without scheduling a retry.
    pub rate_limits: BTreeMap<String, String>,
    /// Time spent on the attempt when this metadata was captured.
    pub elapsed: Duration,
}

/// Structured service error, with the supplied credential redacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    /// Service error type. Preserve unfamiliar values for future compatibility.
    pub kind: String,
    /// Optional service code for more specific handling.
    pub code: Option<String>,
    /// Parameter identified by the service, if supplied.
    pub param: Option<String>,
    /// Human-readable description. Avoid logging arbitrary service text.
    pub message: String,
}

/// Transport classification independent of the underlying HTTP library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportErrorKind {
    /// The configured deadline elapsed.
    Timeout,
    /// The transport reported a connection failure.
    Connection,
    /// A transport failure outside the timeout and connection categories.
    Other,
}

/// Errors contain neither a raw HTTP error nor a response body.
/// Transport failure/cancellation is NOT evidence of rollback.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Client settings or credentials could not be used to construct the client.
    #[error("invalid client configuration: {message}")]
    Configuration { message: &'static str },
    /// Local request validation failed before dispatch.
    #[error("invalid request: {message}")]
    InvalidRequest { message: String },
    /// No usable response arrived. A write may still have committed.
    #[error("HTTP transport failed ({kind:?}); remote outcome may be unknown")]
    Transport { kind: TransportErrorKind },
    /// Headers arrived but the response body could not be read completely.
    #[error("HTTP response body could not be read ({kind:?}); remote outcome may be unknown")]
    ResponseBody {
        kind: TransportErrorKind,
        metadata: ResponseMetadata,
    },
    /// The response could not be decoded or violated an expected invariant.
    #[error("invalid API response: {message}")]
    Decode {
        message: &'static str,
        metadata: ResponseMetadata,
    },
    /// The service returned an unsuccessful HTTP status. Inspect the status and code.
    #[error("Lightfield HTTP {}: {}", metadata.status, error.message)]
    Api {
        error: Box<ApiError>,
        metadata: ResponseMetadata,
    },
    /// Waiting stopped at the caller’s request. Check remote state before replay.
    #[error("request cancelled; cancellation does not establish the remote outcome")]
    Cancelled { metadata: Option<ResponseMetadata> },
    /// The response exceeded the byte limit. Reconcile writes before attempting again.
    #[error("API response exceeded the configured byte limit")]
    ResponseTooLarge { metadata: ResponseMetadata },
}

impl ClientError {
    /// Return response headers and status when available, including on incomplete body reads.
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
