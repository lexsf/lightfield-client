//! Published automation configuration. Each operation makes a single request.

use std::collections::BTreeMap;
use std::fmt;

use reqwest::Method;
use serde::{de, Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};
use serde_with_macros::skip_serializing_none;

use super::{ConfigClient, ConfigError, ConfigResult};
use crate::{ApiResponse, ListPage, MemberQuery};

/// A single page, with the same 1–25 limit and safe-integer offset as member reads.
pub type AutomationListQuery = MemberQuery;

/// List entry describing an automation without its complete published steps.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationSummary {
    #[serde(deserialize_with = "crate::types::nonempty_string")]
    pub id: String,
    pub object_type: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_run_at: Option<String>,
    pub last_failure_at: Option<String>,
    pub step_count: u64,
    pub trigger_types: Vec<String>,
}

/// Published automation detail, including steps and trigger configuration.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    #[serde(deserialize_with = "crate::types::nonempty_string")]
    pub id: String,
    pub object_type: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_run_at: Option<String>,
    pub last_failure_at: Option<String>,
    pub model: String,
    pub run_as: Published<PublishedRunAs>,
    pub steps: Vec<Published<PublishedStep>>,
    pub triggers: Vec<Published<PublishedTrigger>>,
}

/// Unknown type tags retain their full object for callers inspecting a newer server.
#[derive(Clone, PartialEq)]
pub enum Published<T> {
    Known(T),
    Unknown(Map<String, Value>),
}

impl<T: fmt::Debug> fmt::Debug for Published<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Known(value) => value.fmt(f),
            Self::Unknown(_) => f.write_str("Unknown([REDACTED])"),
        }
    }
}

trait Tagged {
    const TAGS: &'static [&'static str];
}

impl<'de, T: Tagged + de::DeserializeOwned> Deserialize<'de> for Published<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = Map::<String, Value>::deserialize(deserializer)?;
        let tag = fields
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| de::Error::custom("missing automation type tag"))?;
        if T::TAGS.contains(&tag) {
            serde_json::from_value(Value::Object(fields))
                .map(Self::Known)
                .map_err(de::Error::custom)
        } else {
            Ok(Self::Unknown(fields))
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
/// Execution identity reported by the service.
pub enum PublishedRunAs {
    Workspace,
    Member { member_id: String },
    FromInput,
}

impl Tagged for PublishedRunAs {
    const TAGS: &'static [&'static str] = &["WORKSPACE", "MEMBER", "FROM_INPUT"];
}

/// An operation in a published automation. Step data may contain secrets.
#[derive(Clone, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PublishedStep {
    Agent {
        id: String,
        name: String,
        prompt: String,
        permissions: Option<Vec<Published<PublishedPermission>>>,
    },
    Code {
        id: String,
        name: String,
        command: String,
        description: Option<String>,
        permissions: Option<Vec<Published<PublishedPermission>>>,
    },
    Sleep {
        id: String,
        name: String,
        duration: SleepDuration,
        unit: String,
    },
}

impl Tagged for PublishedStep {
    const TAGS: &'static [&'static str] = &["AGENT", "CODE", "SLEEP"];
}

/// Access granted to a published automation step.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PublishedPermission {
    Tool(ToolPermission),
    Mcp(McpPermission),
    Api(ApiPermission),
    Network(NetworkPermission<String>),
}

impl Tagged for PublishedPermission {
    const TAGS: &'static [&'static str] = &["TOOL", "MCP", "API", "NETWORK"];
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
/// Event or schedule that can launch a published automation.
pub enum PublishedTrigger {
    Manual,
    Webhook {
        url: Option<WebhookUrl>,
        example_result: Option<WebhookExample>,
    },
    Scheduled {
        schedule: AutomationSchedule,
    },
    RecordCreated {
        object_type: String,
    },
    RecordUpdated {
        object_type: String,
        watched_fields: Option<Vec<String>>,
        watched_relationships: Option<Vec<WatchedRelationship<String>>>,
    },
    SequenceReply,
}

impl Tagged for PublishedTrigger {
    const TAGS: &'static [&'static str] = &[
        "MANUAL",
        "WEBHOOK",
        "SCHEDULED",
        "RECORD_CREATED",
        "RECORD_UPDATED",
        "SEQUENCE_REPLY",
    ];
}

// These values can contain credentials or caller-provided example data. Redact
// their contents even when Debug is invoked on a nested field directly.
macro_rules! redacted_debug {
    ($($name:ident),+ $(,)?) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "([REDACTED])"))
            }
        }
    )+}
}

/// Sensitive webhook endpoint. Expose only when making an authorized request.
#[derive(Clone, Deserialize, PartialEq)]
#[serde(transparent)]
pub struct WebhookUrl(String);
impl WebhookUrl {
    /// Access the URL that starts a run. Treat it as a credential.
    pub fn expose_url(&self) -> &str {
        &self.0
    }
}

/// Sensitive HTTP headers for a network permission. Serialization includes their values.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(transparent)]
pub struct PermissionHeaders(pub BTreeMap<String, String>);

/// Sample webhook payload and its extracted fields. Treat both as sensitive.
#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct WebhookExample {
    pub json: WebhookJson,
    pub parsed: Vec<WebhookExampleField>,
}

/// Object or array accepted as a webhook sample.
#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum WebhookJson {
    Object(Map<String, Value>),
    Array(Vec<Value>),
}

/// A path and optional sample value extracted from a webhook payload.
#[skip_serializing_none]
#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct WebhookExampleField {
    pub path: Vec<String>,
    pub label: Option<String>,
    pub value: Option<Value>,
}

redacted_debug!(
    WebhookUrl,
    PermissionHeaders,
    WebhookExample,
    WebhookJson,
    WebhookExampleField,
    PublishedStep
);

/// Delay specified as a number or a runtime expression.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum SleepDuration {
    Number(Number),
    Expression(String),
}

/// Grant access to a named tool.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ToolPermission {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Allow selected tools from one MCP connector.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct McpPermission {
    pub connector: String,
    pub tools: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// API scopes granted to an automation step.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ApiPermission {
    pub scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Allow requests to a domain, optionally constrained by HTTP method.
#[skip_serializing_none]
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct NetworkPermission<M> {
    pub domain: String,
    pub method: Option<M>,
    pub headers: Option<PermissionHeaders>,
    pub reason: Option<String>,
}

/// Cron expression and the time zone used to interpret it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct AutomationSchedule {
    pub cron: String,
    pub timezone: String,
}

/// Relationship key and optional direction monitored by a trigger.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct WatchedRelationship<D> {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<D>,
}

fn automation_path<const N: usize>(suffix: [&str; N]) -> Vec<String> {
    let mut path = vec!["v1".into(), "automations".into()];
    path.extend(suffix.map(str::to_owned));
    path
}

impl ApiResponse<Automation> {
    fn for_automation(self, id: &str) -> ConfigResult<Automation> {
        self.ensure("returned automation ID does not match request", |row| {
            row.id == id
        })
        .map_err(Into::into)
    }
}

mod writes;
pub use writes::*;

impl ConfigClient<'_> {
    /// Fetch one summary page of published automations, newest first.
    pub async fn list_automations(
        &self,
        page: &AutomationListQuery,
    ) -> ConfigResult<ListPage<AutomationSummary>> {
        let query = page.pairs().map_err(ConfigError::invalid)?;
        self.without_body(Method::GET, automation_path([]), query)
            .await
    }

    /// Read a published automation including its step IDs and trigger details.
    pub async fn retrieve_automation(&self, id: &str) -> ConfigResult<Automation> {
        self.without_body::<Automation>(Method::GET, automation_path([id]), vec![])
            .await?
            .for_automation(id)
    }
}
