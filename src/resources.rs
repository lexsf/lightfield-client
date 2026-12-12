//! Resource routing and operation-specific write envelopes.

use std::collections::BTreeMap;

use serde::{
    ser::{Error as _, SerializeMap},
    Deserialize, Deserializer, Serialize, Serializer,
};
use serde_json::Value;

use crate::client::path;

/// A standard collection or a workspace-specific object identified by slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Account,
    Contact,
    Opportunity,
    Note,
    Task,
    Custom { slug: String },
}

impl Target {
    /// Canonical object type used in schemas and record projections.
    pub fn object_type(&self) -> &str {
        match self {
            Self::Account => "account",
            Self::Contact => "contact",
            Self::Opportunity => "opportunity",
            Self::Note => "note",
            Self::Task => "task",
            Self::Custom { slug } => slug,
        }
    }

    /// Built-in types may have a system prefix. Custom slugs must match exactly.
    pub fn matches_object_type(&self, wire: &str) -> bool {
        match self {
            Self::Custom { slug } => wire == slug,
            _ => wire.strip_prefix('$').unwrap_or(wire) == self.object_type(),
        }
    }

    /// Unencoded path segments. The transport must append them using a URL API.
    pub fn list_segments(&self) -> Result<Vec<String>, String> {
        let collection = match self {
            Self::Account => "accounts",
            Self::Contact => "contacts",
            Self::Opportunity => "opportunities",
            Self::Note => "notes",
            Self::Task => "tasks",
            Self::Custom { slug } => {
                validate_segment(slug)?;
                return Ok(path(["v1", "objects", slug]));
            }
        };
        Ok(path(["v1", collection]))
    }

    /// Build the creation path, including the values subresource for custom objects.
    pub fn create_segments(&self) -> Result<Vec<String>, String> {
        let mut segments = self.list_segments()?;
        if matches!(self, Self::Custom { .. }) {
            segments.push("values".to_owned());
        }
        Ok(segments)
    }

    /// Validate the ID and append it to the target’s record collection path.
    pub fn record_segments(&self, id: &str) -> Result<Vec<String>, String> {
        validate_segment(id)?;
        let mut segments = self.create_segments()?;
        segments.push(id.to_owned());
        Ok(segments)
    }

    /// Build the schema path for this target, validating any custom slug.
    pub fn definitions_segments(&self) -> Result<Vec<String>, String> {
        let mut segments = self.list_segments()?;
        segments.push("definitions".to_owned());
        Ok(segments)
    }
}

pub(crate) fn validate_segment(segment: &str) -> Result<(), String> {
    if segment.trim().is_empty()
        || matches!(segment, "." | "..")
        || segment.chars().any(char::is_control)
    {
        return Err(
            "path segment must be nonempty, non-dot, and contain no control characters".into(),
        );
    }
    Ok(())
}

pub(crate) fn validate_wire_key(key: &str) -> Result<(), String> {
    let slug = key.strip_prefix('$').unwrap_or(key);
    if slug.is_empty()
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("field or relationship key must be a slug, optionally prefixed with $".into());
    }
    Ok(())
}

/// A missing key leaves the field alone. A JSON null decodes to `Clear`,
/// and any other supplied JSON value decodes to `Value`. `Omit` explicitly
/// leaves a key out when serializing the enclosing request.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldWrite {
    /// Leave the key out of the payload, preserving an existing value on update.
    Omit,
    /// Send an explicit JSON null. The workspace must permit clearing this field.
    Clear,
    /// Supply a field value directly, including false, zero or an empty array.
    Value(Value),
}

impl<'de> Deserialize<'de> for FieldWrite {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::Null => Self::Clear,
            value => Self::Value(value),
        })
    }
}

/// Initial relationships are IDs, never update-operation wrappers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CreateRelationship {
    /// Link a single target by record ID.
    One(String),
    /// Link multiple targets by record ID.
    Many(Vec<String>),
}

/// A single explicit relationship update. Whole-list replacement is not assumed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateRelationship {
    /// Add the listed IDs to a multi-valued relationship.
    Add(Vec<String>),
    /// Remove only the listed IDs from a multi-valued relationship.
    Remove(Vec<String>),
    /// Replace a single link or clear it with `None` if permitted.
    Replace(Option<String>),
}

/// Initial field values and relationship links for a new record.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRequest {
    pub fields: BTreeMap<String, FieldWrite>,
    #[serde(default)]
    pub relationships: BTreeMap<String, CreateRelationship>,
    /// Valid only on Account and Contact creation. None keeps the API default.
    pub skip_enrichment: Option<bool>,
}

/// Field changes and relationship operations for an existing record.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateRequest {
    #[serde(default)]
    pub fields: BTreeMap<String, FieldWrite>,
    #[serde(default)]
    pub relationships: BTreeMap<String, UpdateRelationship>,
}

impl Serialize for UpdateRelationship {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Use an ordinary one-entry map, like the JSON value historically emitted
        // by UpdateRequest, for callers using other Serde formats as well.
        match self {
            Self::Add(ids) => serializer.collect_map([("add", ids)]),
            Self::Remove(ids) => serializer.collect_map([("remove", ids)]),
            Self::Replace(Some(id)) => serializer.collect_map([("replace", id)]),
            Self::Replace(None) => serializer.collect_map([("replace", &Value::Null)]),
        }
    }
}

trait RelationshipWrite: Serialize {
    fn validate(&self) -> Result<(), String>;
}

fn validate_ids(ids: &[String]) -> Result<(), String> {
    ids.iter().try_for_each(|id| validate_segment(id))
}

impl RelationshipWrite for CreateRelationship {
    fn validate(&self) -> Result<(), String> {
        match self {
            Self::One(id) => validate_segment(id),
            Self::Many(ids) => validate_ids(ids),
        }
    }
}

impl RelationshipWrite for UpdateRelationship {
    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Add(ids) | Self::Remove(ids) if ids.is_empty() => {
                Err("add/remove needs at least one relationship ID".into())
            }
            Self::Add(ids) | Self::Remove(ids) => validate_ids(ids),
            Self::Replace(Some(id)) => validate_segment(id),
            Self::Replace(None) => Ok(()),
        }
    }
}

impl FieldWrite {
    fn wire(&self) -> Option<&Value> {
        match self {
            Self::Omit => None,
            Self::Clear => Some(&Value::Null),
            Self::Value(value) => Some(value),
        }
    }
}

struct Fields<'a> {
    entries: &'a BTreeMap<String, FieldWrite>,
    len: usize,
}

impl Serialize for Fields<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len))?;
        for (key, field) in self.entries {
            if let Some(value) = field.wire() {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

struct WriteBody<'a, R> {
    fields: Option<Fields<'a>>,
    relationships: &'a BTreeMap<String, R>,
    skip_enrichment: Option<bool>,
}

impl<'a, R: RelationshipWrite> WriteBody<'a, R> {
    fn checked(
        fields: &'a BTreeMap<String, FieldWrite>,
        relationships: &'a BTreeMap<String, R>,
        include_empty_fields: bool,
        skip_enrichment: Option<bool>,
    ) -> Result<Self, String> {
        let mut len = 0;
        for (key, value) in fields {
            validate_wire_key(key)?;
            len += usize::from(value.wire().is_some());
        }
        for (key, relation) in relationships {
            validate_wire_key(key)?;
            relation.validate()?;
        }
        Ok(Self {
            fields: (include_empty_fields || len > 0).then_some(Fields {
                entries: fields,
                len,
            }),
            relationships,
            skip_enrichment,
        })
    }
}

impl<R: RelationshipWrite> Serialize for WriteBody<'_, R> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_relationships = !self.relationships.is_empty();
        let len = usize::from(self.fields.is_some())
            + usize::from(has_relationships)
            + usize::from(self.skip_enrichment.is_some());
        let mut map = serializer.serialize_map(Some(len))?;
        if let Some(fields) = &self.fields {
            map.serialize_entry("fields", fields)?;
        }
        if has_relationships {
            map.serialize_entry("relationships", self.relationships)?;
        }
        if let Some(skip) = self.skip_enrichment {
            map.serialize_entry("skipEnrichment", &skip)?;
        }
        map.end()
    }
}

impl CreateRequest {
    fn checked(&self) -> Result<WriteBody<'_, CreateRelationship>, String> {
        WriteBody::checked(
            &self.fields,
            &self.relationships,
            true,
            self.skip_enrichment,
        )
    }

    /// Validate and encode the create payload, leaving omitted fields out of the JSON.
    pub fn to_value(&self) -> Result<Value, String> {
        serde_json::to_value(self.checked()?).map_err(|e| e.to_string())
    }
}

impl UpdateRequest {
    fn checked(&self) -> Result<WriteBody<'_, UpdateRelationship>, String> {
        WriteBody::checked(&self.fields, &self.relationships, false, None)
    }

    /// Validate and encode the update, preserving the difference between null and omission.
    pub fn to_value(&self) -> Result<Value, String> {
        serde_json::to_value(self.checked()?).map_err(|e| e.to_string())
    }
}

impl Serialize for CreateRequest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.checked()
            .map_err(S::Error::custom)?
            .serialize(serializer)
    }
}

impl Serialize for UpdateRequest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.checked()
            .map_err(S::Error::custom)?
            .serialize(serializer)
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum MutationBody<'a> {
    Create(WriteBody<'a, CreateRelationship>),
    Update(WriteBody<'a, UpdateRelationship>),
}

/// One create, update, trash or restore intent, independent of the transport.
#[derive(Debug, Clone, PartialEq)]
pub enum MutationRequest {
    Create {
        target: Target,
        body: CreateRequest,
        idempotency_key: Option<String>,
    },
    Update {
        target: Target,
        id: String,
        body: UpdateRequest,
        idempotency_key: Option<String>,
    },
    Trash {
        target: Target,
        id: String,
    },
    Restore {
        target: Target,
        id: String,
    },
}

impl MutationRequest {
    /// Return the collection affected by this mutation.
    pub fn target(&self) -> &Target {
        match self {
            Self::Create { target, .. }
            | Self::Update { target, .. }
            | Self::Trash { target, .. }
            | Self::Restore { target, .. } => target,
        }
    }

    /// Return the HTTP verb used for this operation.
    pub fn method(&self) -> &'static str {
        self.http_method().as_str()
    }

    pub(crate) fn http_method(&self) -> &'static reqwest::Method {
        match self {
            Self::Trash { .. } => &reqwest::Method::DELETE,
            _ => &reqwest::Method::POST,
        }
    }

    /// Validate and assemble path components before URL encoding.
    pub fn path_segments(&self) -> Result<Vec<String>, String> {
        let Some(id) = self.expected_id() else {
            return self.target().create_segments();
        };
        let mut path = self.target().record_segments(id)?;
        if matches!(self, Self::Restore { .. }) {
            path.push("restore".into());
        }
        Ok(path)
    }

    /// Return the caller-supplied replay key, if present on a create or update.
    pub fn idempotency_key(&self) -> Option<&str> {
        match self {
            Self::Create {
                idempotency_key, ..
            }
            | Self::Update {
                idempotency_key, ..
            } => idempotency_key.as_deref(),
            _ => None,
        }
    }

    /// Return the ID to check on the response. Creates have no prior record ID.
    pub fn expected_id(&self) -> Option<&str> {
        match self {
            Self::Create { .. } => None,
            Self::Update { id, .. } | Self::Trash { id, .. } | Self::Restore { id, .. } => Some(id),
        }
    }

    /// Check the path and body locally. Workspace field rules still require schema validation.
    pub fn validate(&self) -> Result<(), String> {
        self.path_segments()?;
        self.checked_body().map(|_| ())
    }

    /// Validate and encode the payload, returning `None` for operations without a body.
    pub fn body(&self) -> Result<Option<Value>, String> {
        self.path_segments()?;
        self.checked_body()?
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| e.to_string())
    }

    pub(crate) fn checked_body(&self) -> Result<Option<impl Serialize + '_>, String> {
        if let Some(key) = self.idempotency_key() {
            if !(1..=255).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(
                    "idempotency key must contain 1 to 255 printable non-space ASCII characters"
                        .into(),
                );
            }
        }
        match self {
            Self::Create { target, body, .. } => {
                if body.skip_enrichment.is_some()
                    && !matches!(target, Target::Account | Target::Contact)
                {
                    return Err(
                        "skipEnrichment is supported only for Account and Contact creation".into(),
                    );
                }
                Ok(Some(MutationBody::Create(body.checked()?)))
            }
            Self::Update {
                target: Target::Custom { .. },
                idempotency_key: Some(_),
                ..
            } => Err("idempotency protection for custom-object updates is unconfirmed".into()),
            Self::Update { body, .. } => Ok(Some(MutationBody::Update(body.checked()?))),
            Self::Trash { .. } | Self::Restore { .. } => Ok(None),
        }
    }
}
