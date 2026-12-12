#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod auth;
mod client;
pub mod config;
mod error;
mod query;
mod resources;
mod types;

pub use auth::*;
pub use client::{ApiResponse, ClientConfig, LightfieldClient, MutationResponse, PreparedMutation};
pub use error::{ApiError, ClientError, ResponseMetadata, TransportErrorKind};
pub use query::*;
pub use resources::*;
pub use secrecy::SecretString;
pub use tokio_util::sync::CancellationToken;
pub use types::*;

/// Installed client crate version recorded with durable mutation approvals.
pub const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default production API origin.
pub const DEFAULT_BASE_URL: &str = "https://api.lightfield.app";

/// Default protocol date. Override it with [`ClientConfig::api_version`].
pub const API_VERSION: &str = "2026-03-01";
