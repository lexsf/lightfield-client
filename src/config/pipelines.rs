//! Configure a pipeline and its ordered stages on a CRM object type.

use super::{
    ConfigClient, ConfigDefinitions, ConfigResult, ConfigTarget, DefinitionOption, OptionColor,
    Patch,
};
use crate::client::RequestContext;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Number;
use std::collections::HashMap;

/// A pipeline option and its stage options from an explicit definitions read.
#[derive(Debug)]
pub struct DiscoveredPipeline<'a> {
    /// `id` identifies the pipeline; `label` is its display name.
    pub option: &'a DefinitionOption,
    /// Display order is inherited from the object's `$stage` select options.
    pub stages: Vec<&'a DefinitionOption>,
}

impl ConfigDefinitions {
    /// Join stage options to pipeline options by parent ID. Returns `None`
    /// when either option list is unavailable, pipeline IDs repeat, or a
    /// stage's parent cannot be resolved.
    pub fn pipelines(&self) -> Option<Vec<DiscoveredPipeline<'_>>> {
        let options = |key| {
            self.field_definitions
                .get(key)?
                .type_configuration
                .as_ref()?
                .options
                .as_deref()
        };
        let pipelines = options("$pipeline")?;
        let stages = options("$stage")?;
        let mut discovered = Vec::with_capacity(pipelines.len());
        let mut by_id = HashMap::with_capacity(pipelines.len());
        for (index, option) in pipelines.iter().enumerate() {
            if by_id.insert(option.id.as_str(), index).is_some() {
                return None;
            }
            discovered.push(DiscoveredPipeline {
                option,
                stages: Vec::new(),
            });
        }
        for stage in stages {
            let index = *by_id.get(stage.parent_id.as_deref()?)?;
            discovered[index].stages.push(stage);
        }
        Some(discovered)
    }
}

/// Business outcome represented by a pipeline stage.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StageCategory {
    Active,
    Completed,
}

/// Visual marker for a pipeline stage.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StageIcon {
    Backlog,
    Qualification,
    Discovery,
    Active,
    Negotiation,
    ClosedWon,
    ClosedLost,
}

config_write_models!(
    /// Stage definition for a new pipeline.
    pub struct NewStage {
        pub label: String,
        pub color: OptionColor,
        pub icon: StageIcon,
        pub category: StageCategory,
        /// Set a stable stage ID, or omit it to receive a server-generated ID.
        pub id: Option<String>,
        pub description: Patch<String>,
        /// Percentage in the range 0–100 on a forecast-enabled pipeline.
        pub forecast_percentage: Patch<Number>,
    },

    /// Initial pipeline settings and ordered stages.
    pub struct CreatePipeline {
        pub name: String,
        pub slug: Option<String>,
        pub description: Patch<String>,
        pub forecast_enabled: Option<bool>,
        pub stages: Option<Vec<NewStage>>,
    },

    /// One entry in the full ordered replacement list. An ID alone retains a stage.
    #[derive(Default)]
    pub struct StagePatch {
        pub id: Option<String>,
        pub label: Option<String>,
        pub color: Option<OptionColor>,
        pub icon: Option<StageIcon>,
        pub category: Option<StageCategory>,
        pub description: Patch<String>,
        pub forecast_percentage: Patch<Number>,
    },

    /// Changes to pipeline settings. Supplying stages replaces the stage list.
    #[derive(Default)]
    pub struct PipelinePatch {
        pub name: Option<String>,
        pub description: Patch<String>,
        pub forecast_enabled: Option<bool>,
        /// Omit to preserve stages. When supplied, every retained ID must be present.
        pub stages: Option<Vec<StagePatch>>,
    }
);

impl CreatePipeline {
    /// Create a named pipeline with service defaults for its optional settings.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            slug: None,
            description: Patch::Omit,
            forecast_enabled: None,
            stages: None,
        }
    }
}

impl StagePatch {
    /// Keep this existing stage in the replacement list without changing its properties.
    pub fn retain(id: impl Into<String>) -> Self {
        Self {
            id: Some(id.into()),
            ..Self::default()
        }
    }
}

/// Result of creating or updating a pipeline. Every stage includes its ID and label.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pipeline {
    #[serde(deserialize_with = "crate::types::nonempty_string")]
    pub id: String,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub forecast_enabled: bool,
    pub stages: Vec<DefinitionOption>,
}

/// Choose between estimating impact and applying the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    Preview,
    Apply,
}

impl ApplyMode {
    fn query(self) -> Vec<(String, String)> {
        match self {
            Self::Preview => vec![("dryRun".into(), "true".into())],
            Self::Apply => Vec::new(),
        }
    }
}

/// Select preview or apply mode and whether to force the operation.
#[derive(Debug, Clone, Copy)]
pub struct UpdatePipelineOptions {
    pub mode: ApplyMode,
    /// Explicit confirmation when the supplied stages omit current stage IDs.
    pub force: bool,
}

/// Estimated number of records affected by a proposed change.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineImpact {
    pub affected_record_count: u64,
}

/// Impact estimate for a preview or the result of applying the change.
#[derive(Debug, Clone)]
pub enum PipelineUpdateResult {
    Preview(PipelineImpact),
    Applied(Pipeline),
}

impl ConfigClient<'_> {
    /// Create a pipeline with its initial stage order.
    pub async fn create_pipeline(
        &self,
        target: &ConfigTarget,
        pipeline: &CreatePipeline,
    ) -> ConfigResult<Pipeline> {
        let response = self
            .post::<Pipeline>(target.path(["pipelines"])?, pipeline)
            .await?;
        Ok(response.ensure(
            "returned pipeline slug does not match the request",
            |created| {
                pipeline
                    .slug
                    .as_ref()
                    .is_none_or(|slug| *slug == created.slug)
            },
        )?)
    }

    /// Preview or apply one update. Only a separate caller request can apply
    /// changes after a preview. A supplied stage list replaces the entire list.
    pub async fn update_pipeline(
        &self,
        target: &ConfigTarget,
        id_or_slug: &str,
        patch: &PipelinePatch,
        options: UpdatePipelineOptions,
    ) -> ConfigResult<PipelineUpdateResult> {
        let path = target.path(["pipelines", id_or_slug])?;
        let mut query = options.mode.query();
        if options.force {
            query.push(("force".into(), "true".into()));
        }
        let response = self
            .post_with_context(path, query, patch, RequestContext::PipelineUpdate)
            .await?;
        match options.mode {
            ApplyMode::Preview => Ok(response
                .decode::<PipelineImpact>()?
                .map(PipelineUpdateResult::Preview)),
            ApplyMode::Apply => {
                let pipeline = response.decode::<Pipeline>()?.ensure(
                    "returned pipeline ID and slug do not match the request",
                    |pipeline| pipeline.id == id_or_slug || pipeline.slug == id_or_slug,
                )?;
                Ok(pipeline.map(PipelineUpdateResult::Applied))
            }
        }
    }

    /// Preview or delete a pipeline. Applying clears its stages on affected records.
    pub async fn delete_pipeline(
        &self,
        target: &ConfigTarget,
        id_or_slug: &str,
        mode: ApplyMode,
    ) -> ConfigResult<PipelineImpact> {
        self.without_body(
            Method::DELETE,
            target.path(["pipelines", id_or_slug])?,
            mode.query(),
        )
        .await
    }
}
