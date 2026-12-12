//! Authentication metadata. Credentials are supplied separately to the client.

use crate::types::open_response_objects;
use serde::{Deserialize, Serialize};

open_response_objects!(
    (Debug, Clone, PartialEq, Serialize, Deserialize),
    /// Metadata returned by `GET /v1/auth/validate`.
    ///
    /// An empty scope list means full API scope, not unrestricted record visibility.
    /// It does not identify a workspace. Callers must check `active` and the credential
    /// family before treating the response as a usable connection.
    pub struct AuthValidation {
        pub active: bool,
        pub scopes: Vec<String>,
        pub subject_type: String,
        pub token_type: String,
    }
);
