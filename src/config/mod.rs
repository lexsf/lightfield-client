//! Typed workspace configuration operations. Each call makes at most one HTTP attempt.

// Configuration writes omit absent fields and empty definition maps while retaining explicit nulls.
macro_rules! config_write_models {
    ($($model:item),+ $(,)?) => {
        $(
            #[serde_with_macros::apply(
                crate = "serde_with_macros",
                Option => #[serde(skip_serializing_if = "Option::is_none")],
                Patch => #[serde(skip_serializing_if = "Patch::is_omit")],
                BTreeMap => #[serde(skip_serializing_if = "BTreeMap::is_empty")],
            )]
            #[derive(Debug, Clone, serde::Serialize)]
            #[serde(rename_all = "camelCase")]
            $model
        )+
    };
}

mod automations;
mod definitions;
mod objects;
mod pipelines;
pub use automations::*;
pub use definitions::*;
pub use objects::*;
pub use pipelines::*;

use crate::client::RequestContext::{self, WorkspaceConfig};
use crate::{
    ApiResponse, CancellationToken, ClientError, LightfieldClient, ResponseMetadata, Target,
};
use reqwest::Method;
use serde::{de::DeserializeOwned, Serialize, Serializer};
use std::fmt;

/// Object families with writable definitions and pipelines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigTarget {
    Account,
    Contact,
    Opportunity,
    Custom { slug: String },
}

impl ConfigTarget {
    fn record_target(&self) -> Target {
        match self {
            Self::Account => Target::Account,
            Self::Contact => Target::Contact,
            Self::Opportunity => Target::Opportunity,
            Self::Custom { slug } => Target::Custom { slug: slug.clone() },
        }
    }

    fn path<const N: usize>(&self, suffix: [&str; N]) -> Result<Vec<String>, ConfigError> {
        let mut path = self
            .record_target()
            .list_segments()
            .map_err(ConfigError::invalid)?;
        path.extend(suffix.map(str::to_owned));
        Ok(path)
    }
}

/// A borrowed configuration interface. Construct it with [`LightfieldClient::config`].
#[derive(Clone)]
pub struct ConfigClient<'a> {
    client: &'a LightfieldClient,
    cancellation: CancellationToken,
}

type ConfigResult<T> = Result<ApiResponse<T>, ConfigError>;
type Query = Vec<(String, String)>;

impl<'a> ConfigClient<'a> {
    pub(crate) fn new(client: &'a LightfieldClient) -> Self {
        Self {
            client,
            cancellation: CancellationToken::new(),
        }
    }

    /// Use a caller-owned token. Cancellation after dispatch can leave the remote outcome unknown.
    pub fn with_cancellation(mut self, token: CancellationToken) -> Self {
        self.cancellation = token;
        self
    }

    async fn without_body<T: DeserializeOwned>(
        &self,
        method: Method,
        path: Vec<String>,
        query: Query,
    ) -> ConfigResult<T> {
        let response = self
            .client
            .execute(
                method,
                path,
                query,
                None,
                &self.cancellation,
                WorkspaceConfig,
            )
            .await?;
        Ok(response.decode()?)
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: Vec<String>,
        input: &impl Serialize,
    ) -> ConfigResult<T> {
        let response = self
            .post_with_context(path, vec![], input, WorkspaceConfig)
            .await?;
        Ok(response.decode()?)
    }

    async fn post_with_context(
        &self,
        path: Vec<String>,
        query: Query,
        input: &impl Serialize,
        context: RequestContext,
    ) -> ConfigResult<Vec<u8>> {
        let payload = self
            .client
            .encode_body(input, "cannot encode configuration JSON")?;
        self.client
            .execute(
                Method::POST,
                path,
                query,
                Some(payload),
                &self.cancellation,
                context,
            )
            .await
    }
}

/// A nullable update property: keep its current value, clear it, or assign a value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Patch<T> {
    #[default]
    Omit,
    Clear,
    Set(T),
}

impl<T> Patch<T> {
    /// Return whether serialization will leave the containing property out of the patch.
    pub fn is_omit(&self) -> bool {
        matches!(self, Self::Omit)
    }
}

impl<T: Serialize> Serialize for Patch<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Omit => Err(serde::ser::Error::custom(
                "omit this property when serializing its enclosing object",
            )),
            Self::Clear => serializer.serialize_none(),
            Self::Set(value) => value.serialize(serializer),
        }
    }
}

/// Service diagnostics for a specific part of a definition change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionIssue {
    pub code: String,
    pub path: String,
    pub message: String,
}

/// Transport metadata for a configuration failure. Only definition writes expose
/// `issues` and `applied`. For those writes, `None` means the service supplied
/// no usable list, and `Some(vec![])` means it explicitly returned an empty list.
pub struct ConfigError {
    /// HTTP failures retain the service type, code and response metadata. The
    /// message is client-generated and the free-form service parameter is omitted.
    pub source: Box<ClientError>,
    pub issues: Option<Vec<DefinitionIssue>>,
    pub applied: Option<Vec<String>>,
    /// Unverified ID hints parsed from a pipeline update's stage-removal conflict message.
    /// A quoted stage label can look like multiple entries. An empty list means no hints
    /// were available. Before forcing an update, read the target's current definitions,
    /// find the pipeline with [`ConfigDefinitions::pipelines`], and compare its stage IDs
    /// with the IDs retained in [`PipelinePatch::stages`] to determine the proposed removals.
    pub stage_removal_id_hints: Vec<String>,
}

impl ConfigError {
    /// Return available HTTP metadata, including for configuration failures with a response.
    pub fn metadata(&self) -> Option<&ResponseMetadata> {
        self.source.metadata()
    }

    fn invalid(message: impl Into<String>) -> Self {
        ClientError::InvalidRequest {
            message: message.into(),
        }
        .into()
    }
}

impl From<ClientError> for ConfigError {
    fn from(source: ClientError) -> Self {
        Self {
            source: Box::new(source),
            issues: None,
            applied: None,
            stage_removal_id_hints: Vec::new(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let ClientError::Api { metadata, .. } = &*self.source {
            // The server can echo NETWORK permission headers or secret webhook URLs.
            write!(
                f,
                "Lightfield configuration request failed (HTTP {})",
                metadata.status
            )
        } else {
            fmt::Display::fmt(&self.source, f)
        }
    }
}

impl fmt::Debug for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

fn include_archived(enabled: bool) -> Vec<(String, String)> {
    if enabled {
        vec![("includeArchived".into(), "true".into())]
    } else {
        vec![]
    }
}
