//! Workspace schema reads and keyed changes to fields, relationships, groups and rules.

use std::collections::BTreeMap;

use crate::types::open_response_objects;
use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Number;

use super::{include_archived, ConfigClient, ConfigError, ConfigResult, ConfigTarget, Patch};
use crate::client::RequestContext;

config_write_models!(
    /// A single definitions request may address at most ten definitions. Lightfield checks
    /// the whole request, including references between a new relationship and its group.
    /// Creating an entry requires more properties than editing an existing key.
    #[derive(Default)]
    pub struct DefinitionChanges {
        pub field_definitions: BTreeMap<String, FieldDefinitionPatch>,
        pub relationship_definitions: BTreeMap<String, RelationshipDefinitionPatch>,
        pub relationship_group_definitions: BTreeMap<String, RelationshipGroupPatch>,
        /// Insert `None` to delete a rule. A supplied rule replaces the whole rule.
        pub validation_rules: BTreeMap<String, Option<ValidationRuleWrite>>,
    },

    /// Create with a label and value type. Editing an existing key can send only its label.
    #[derive(Default)]
    pub struct FieldDefinitionPatch {
        pub label: Option<String>,
        pub value_type: Option<DefinitionValueType>,
        pub description: Patch<String>,
        pub archived: Option<bool>,
        pub required: Option<bool>,
        pub formula: Patch<String>,
        pub ai_fillable: Option<AiFillable>,
        pub ai_fillable_prompt: Patch<String>,
        pub type_configuration: Option<FieldTypeConfigurationPatch>,
    },

    /// Type-specific settings for a field definition update.
    #[derive(Default)]
    pub struct FieldTypeConfigurationPatch {
        pub currency: Option<String>,
        pub decimal_places: Patch<i64>,
        pub handle_service: Patch<HandleService>,
        pub multiple_values: Option<bool>,
        /// The complete desired option list in display order.
        pub options: Option<Vec<SelectOptionWrite>>,
        pub parent_field_key: Option<String>,
    },

    /// A choice to include when writing a selection field.
    pub struct SelectOptionWrite {
        pub id: String,
        pub label: String,
        pub color: Option<OptionColor>,
        pub description: Patch<String>,
    },

    /// Changes to a relationship and its inverse.
    #[derive(Default)]
    pub struct RelationshipDefinitionPatch {
        pub label: Option<String>,
        pub description: Patch<String>,
        pub archived: Option<bool>,
        pub object_type: Option<String>,
        pub cardinality: Option<Cardinality>,
        pub inverse: Option<InverseRelationshipPatch>,
        /// An explicit null declares an ungrouped relationship. Membership is fixed after creation.
        pub group_key: Patch<String>,
    },

    /// Changes visible at the other end of a relationship.
    #[derive(Default)]
    pub struct InverseRelationshipPatch {
        pub cardinality: Option<Cardinality>,
        pub label: Option<String>,
    },

    /// Changes to a group of related object links.
    #[derive(Default)]
    pub struct RelationshipGroupPatch {
        pub label: Option<String>,
        pub object_type: Option<String>,
        pub archived: Option<bool>,
        pub inverse: Option<InverseGroupPatch>,
    },

    /// Settings for the inverse side of a relationship group.
    #[derive(Default)]
    pub struct InverseGroupPatch {
        pub label: Option<String>,
    },

    /// Conditional requirements to apply when writing records.
    pub struct ValidationRuleWrite {
        pub name: String,
        pub when: String,
        pub require: Vec<RuleRequirementWrite>,
    },

    /// One expression that must hold when the validation rule applies.
    pub struct RuleRequirementWrite {
        pub expression: String,
        pub id: Option<String>,
    }
);

// The same wire vocabulary describes field definitions and writable value types.
macro_rules! definition_value_types {
    ($($variant:ident => $wire:literal),+ $(,)?) => {
        /// Known field types accepted when authoring definitions.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
        pub enum DefinitionValueType {
            $(#[serde(rename = $wire)] $variant),+
        }

        impl DefinitionValueType {
            pub(crate) fn recognizes(name: &str) -> bool {
                matches!(name, $($wire)|+)
            }
        }
    };
}

definition_value_types! {
    Address => "ADDRESS",
    Checkbox => "CHECKBOX",
    Currency => "CURRENCY",
    Date => "DATE",
    Datetime => "DATETIME",
    Email => "EMAIL",
    FullName => "FULL_NAME",
    Markdown => "MARKDOWN",
    MultiSelect => "MULTI_SELECT",
    Number => "NUMBER",
    SingleSelect => "SINGLE_SELECT",
    SocialHandle => "SOCIAL_HANDLE",
    Telephone => "TELEPHONE",
    Text => "TEXT",
    Url => "URL",
    Html => "HTML",
}

/// Whether AI can populate a field or suggest its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiFillable {
    On,
    Off,
    Suggest,
}

/// Social network associated with a handle field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HandleService {
    Twitter,
    Linkedin,
    Facebook,
    Instagram,
}

/// Display color for a selectable option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OptionColor {
    Red,
    Orange,
    Yellow,
    Lime,
    Green,
    Blue,
    Indigo,
    Purple,
    Copper,
    Gray,
}

/// Number of links allowed at a relationship endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Cardinality {
    HasOne,
    HasMany,
}

open_response_objects!(
    (Debug, Clone, Deserialize),
    /// A GET contains the full visible schema. A POST contains just the addressed entries.
    /// Optional sections distinguish unavailable metadata from a supported but empty map.
    pub struct ConfigDefinitions {
        pub object_type: String,
        pub field_definitions: BTreeMap<String, ConfigFieldDefinition>,
        pub relationship_definitions: BTreeMap<String, ConfigRelationshipDefinition>,
        pub relationship_group_definitions: Option<BTreeMap<String, ConfigRelationshipGroup>>,
        pub validation_rules: Option<BTreeMap<String, ValidationRule>>,
    },
    /// For `ai_fillable_prompt` and `formula`, `None` means the service omitted the
    /// property, `Some(None)` means it returned null, and `Some(Some(text))` holds
    /// the configured text.
    pub struct ConfigFieldDefinition {
        pub label: String,
        pub value_type: String,
        pub id: Option<String>,
        pub slug: Option<String>,
        pub description: Option<String>,
        pub archived: Option<bool>,
        pub archived_at: Option<String>,
        pub read_only: Option<bool>,
        pub system: Option<bool>,
        pub required: Option<bool>,
        pub ai_fillable: Option<String>,
        #[serde(default, deserialize_with = "deserialize_present_nullable")]
        pub ai_fillable_prompt: Option<Option<String>>,
        #[serde(default, deserialize_with = "deserialize_present_nullable")]
        pub formula: Option<Option<String>>,
        pub value_source: Option<String>,
        pub type_configuration: Option<ReadFieldTypeConfiguration>,
    },
    /// For `decimal_places`, `handle_service` and `unique`, `None` means the service
    /// omitted the setting, `Some(None)` means explicit null, and `Some(Some(value))`
    /// carries the configured value.
    pub struct ReadFieldTypeConfiguration {
        pub currency: Option<String>,
        #[serde(default, deserialize_with = "deserialize_present_nullable")]
        pub decimal_places: Option<Option<i64>>,
        #[serde(default, deserialize_with = "deserialize_present_nullable")]
        pub handle_service: Option<Option<String>>,
        pub multiple_values: Option<bool>,
        pub options: Option<Vec<DefinitionOption>>,
        pub parent_field_key: Option<String>,
        #[serde(default, deserialize_with = "deserialize_present_nullable")]
        pub unique: Option<Option<bool>>,
    },
    /// An option returned on a select, pipeline or stage field. Stage order is meaningful.
    pub struct DefinitionOption {
        pub id: String,
        pub label: String,
        pub description: Option<String>,
        pub slug: Option<String>,
        pub parent_id: Option<String>,
        pub category: Option<String>,
        pub color: Option<String>,
        pub icon: Option<String>,
        pub forecast_enabled: Option<bool>,
        /// `None` when omitted, `Some(None)` when unset, or `Some(Some(weight))`.
        #[serde(default, deserialize_with = "deserialize_present_nullable")]
        pub forecast_percentage: Option<Option<Number>>,
    },
    /// Schema for one link, including its target and cardinality.
    pub struct ConfigRelationshipDefinition {
        pub label: String,
        pub cardinality: String,
        pub object_type: String,
        pub id: Option<String>,
        pub slug: Option<String>,
        pub description: Option<String>,
        pub archived: Option<bool>,
        pub archived_at: Option<String>,
        pub group_key: Option<String>,
        pub inverse: Option<RelationshipEnd>,
        pub directions: Option<RelationshipDirections>,
    },
    /// Group of relationships returned together by the configuration API.
    pub struct ConfigRelationshipGroup {
        pub id: String,
        pub archived: bool,
        pub archived_at: Option<String>,
        pub inverse: InverseGroup,
        pub label: String,
        pub object_type: String,
    }
);

fn deserialize_present_nullable<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

/// One endpoint of a directional relationship.
#[derive(Debug, Clone, Deserialize)]
pub struct RelationshipEnd {
    pub cardinality: String,
    pub label: Option<String>,
}

/// Directional metadata can describe just one end of the relationship.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipDirections {
    pub as_source: Option<RelationshipEnd>,
    pub as_destination: Option<RelationshipEnd>,
}

/// Corresponding relationship group on the linked object.
#[derive(Debug, Clone, Deserialize)]
pub struct InverseGroup {
    pub label: String,
}

/// Conditional validation returned in a workspace schema.
#[derive(Debug, Clone, Deserialize)]
pub struct ValidationRule {
    pub name: String,
    pub when: String,
    pub require: Vec<RuleRequirement>,
}

/// A single expression in a returned validation rule.
#[derive(Debug, Clone, Deserialize)]
pub struct RuleRequirement {
    pub id: String,
    pub expression: String,
}

impl ConfigClient<'_> {
    /// Reads the visible schema, optionally including archived definitions.
    pub async fn definitions(
        &self,
        target: &ConfigTarget,
        archived: bool,
    ) -> ConfigResult<ConfigDefinitions> {
        let target = target.record_target();
        Ok(self
            .without_body::<ConfigDefinitions>(
                Method::GET,
                target
                    .definitions_segments()
                    .map_err(ConfigError::invalid)?,
                include_archived(archived),
            )
            .await?
            .check_schema_target(&target, |schema| &schema.object_type)?)
    }

    /// Sends all changes together. A 409 can contain both issues and applied paths.
    pub async fn update_definitions(
        &self,
        target: &ConfigTarget,
        changes: &DefinitionChanges,
    ) -> ConfigResult<ConfigDefinitions> {
        let target = target.record_target();
        Ok(self
            .post_with_context(
                target
                    .definitions_segments()
                    .map_err(ConfigError::invalid)?,
                vec![],
                changes,
                RequestContext::DefinitionWrite,
            )
            .await?
            .decode::<ConfigDefinitions>()?
            .check_schema_target(&target, |schema| &schema.object_type)?)
    }
}
