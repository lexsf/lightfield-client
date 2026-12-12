//! Request-only automation models. A published step ID or webhook URL cannot
//! accidentally be serialized while editing a configuration.

use super::*;
use crate::config::Patch;

/// Model selection for an authored automation.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AutomationModel {
    Auto,
    AutoLow,
    AutoHigh,
    #[serde(rename = "sonnet_5_5")]
    Sonnet55,
    #[serde(rename = "haiku_5_5")]
    Haiku55,
    #[serde(rename = "gpt_6_1_terra")]
    Gpt61Terra,
    #[serde(rename = "gpt_6_luna")]
    Gpt6Luna,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
/// Identity under which the automation should execute.
pub enum AutomationRunAs {
    Workspace,
    Member { member_id: String },
}

/// HTTP method permitted for an outbound automation request.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum NetworkMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

/// Permission variants available to agent steps.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum AgentPermission {
    Tool(ToolPermission),
    Mcp(McpPermission),
    Api(ApiPermission),
    Network(NetworkPermission<NetworkMethod>),
}

/// Code steps accept API and network permissions.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum CodePermission {
    Api(ApiPermission),
    Network(NetworkPermission<NetworkMethod>),
}

/// Unit in which a sleep step interprets its duration.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum SleepUnit {
    Millisecond,
    Second,
    Minute,
    Hour,
    Day,
}

/// An operation to publish as part of an automation.
#[skip_serializing_none]
#[derive(Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum AutomationStep {
    Agent {
        name: String,
        prompt: String,
        permissions: Option<Vec<AgentPermission>>,
    },
    Code {
        name: String,
        command: String,
        description: Option<String>,
        permissions: Option<Vec<CodePermission>>,
    },
    Sleep {
        name: String,
        duration: SleepDuration,
        unit: SleepUnit,
    },
}

/// Which end of a relationship a trigger monitors.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum WatchDirection {
    Source,
    Destination,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
/// Event or schedule that should start a run.
pub enum AutomationTrigger {
    Manual,
    Webhook {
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
        watched_relationships: Option<Vec<WatchedRelationship<WatchDirection>>>,
    },
    SequenceReply,
}

/// Creating an automation makes it live immediately. A MANUAL trigger only
/// starts a run when someone requests one.
#[skip_serializing_none]
#[derive(Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CreateAutomation {
    pub name: String,
    pub steps: Vec<AutomationStep>,
    pub triggers: Vec<AutomationTrigger>,
    pub description: Option<String>,
    pub model: Option<AutomationModel>,
    pub run_as: Option<AutomationRunAs>,
}

impl CreateAutomation {
    /// Build an automation payload. Publishing requires a separate create call.
    pub fn new(
        name: impl Into<String>,
        steps: Vec<AutomationStep>,
        triggers: Vec<AutomationTrigger>,
    ) -> Self {
        Self {
            name: name.into(),
            steps,
            triggers,
            description: None,
            model: None,
            run_as: None,
        }
    }
}

/// Each supplied property replaces its previous value; a supplied array is the
/// full desired list. An omitted array leaves app-configured entries untouched.
#[skip_serializing_none]
#[derive(Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationPatch {
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Patch::is_omit")]
    pub description: Patch<String>,
    pub model: Option<AutomationModel>,
    pub run_as: Option<AutomationRunAs>,
    pub steps: Option<Vec<AutomationStep>>,
    pub triggers: Option<Vec<AutomationTrigger>>,
}

redacted_debug!(AutomationStep, CreateAutomation, AutomationPatch);

/// Service acknowledgement of an automation deletion.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationDeletion {
    #[serde(deserialize_with = "crate::types::nonempty_string")]
    pub id: String,
    pub object_type: String,
    pub deleted: bool,
}

impl ConfigClient<'_> {
    /// Publish a new automation immediately with the supplied steps and triggers.
    pub async fn create_automation(
        &self,
        automation: &CreateAutomation,
    ) -> ConfigResult<Automation> {
        if automation.name.trim().is_empty()
            || automation.steps.is_empty()
            || automation.triggers.is_empty()
        {
            return Err(ConfigError::invalid(
                "creating an automation needs a name, at least one step and at least one trigger",
            ));
        }
        self.post(automation_path([]), automation).await
    }

    /// Publish changes to an existing automation immediately.
    pub async fn update_automation(
        &self,
        id: &str,
        patch: &AutomationPatch,
    ) -> ConfigResult<Automation> {
        if patch.name.as_deref().map(str::trim) == Some("") {
            return Err(ConfigError::invalid("automation name must not be blank"));
        }
        if patch.triggers.as_ref().is_some_and(Vec::is_empty) {
            return Err(ConfigError::invalid(
                "automation requires at least one trigger",
            ));
        }
        self.post::<Automation>(automation_path([id]), patch)
            .await?
            .for_automation(id)
    }

    /// Request that the automation stop triggering new runs.
    pub async fn pause_automation(&self, id: &str) -> ConfigResult<Automation> {
        self.set_automation_state(id, "pause", "PAUSED").await
    }

    /// Reactivate a paused automation, allowing its triggers to start new runs.
    pub async fn resume_automation(&self, id: &str) -> ConfigResult<Automation> {
        self.set_automation_state(id, "resume", "ACTIVE").await
    }

    async fn set_automation_state(
        &self,
        id: &str,
        action: &str,
        expected_status: &str,
    ) -> ConfigResult<Automation> {
        let response = self
            .post::<Automation>(automation_path([id, action]), &serde_json::json!({}))
            .await?
            .for_automation(id)?;
        response
            .ensure(
                "returned automation status does not match the requested state",
                |automation| automation.status == expected_status,
            )
            .map_err(Into::into)
    }

    /// Permanently remove the automation and return the server's receipt.
    pub async fn delete_automation(&self, id: &str) -> ConfigResult<AutomationDeletion> {
        let response: ApiResponse<AutomationDeletion> = self
            .without_body(Method::DELETE, automation_path([id]), vec![])
            .await?;
        response
            .ensure("invalid automation deletion receipt", |receipt| {
                receipt.id == id && receipt.deleted && receipt.object_type == "automation"
            })
            .map_err(Into::into)
    }
}
