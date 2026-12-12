//! Response envelopes with typed stable properties and dynamic workspace fields.

use std::collections::BTreeMap;

use serde::{de, Deserialize, Deserializer, Serialize};
use serde_json::Value;

// Response objects retain unknown properties so a read and subsequent serialization
// preserve additions to the Lightfield schema.
macro_rules! open_response_objects {
    ($derives:tt, $($(#[$attr:meta])* pub struct $name:ident $(<$item:ident>)? { $($fields:tt)* }),+ $(,)?) => {
        $(
            $(#[$attr])*
            #[derive $derives]
            #[serde(rename_all = "camelCase")]
            pub struct $name $(<$item>)? {
                $($fields)*
                #[serde(flatten)]
                /// Additional response properties, keyed by their original wire names.
                pub extra: std::collections::BTreeMap<String, serde_json::Value>,
            }
        )+
    };
}
pub(crate) use open_response_objects;

pub(crate) fn nonempty_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(de::Error::custom(
            "expected a nonempty string without control characters",
        ));
    }
    Ok(value)
}

fn api_integer<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let value = u64::deserialize(d)?;
    if value > crate::query::MAX_API_INTEGER {
        return Err(de::Error::custom(
            "integer exceeds the API's safe integer range",
        ));
    }
    Ok(value)
}

open_response_objects!(
    (Debug, Clone, PartialEq, Serialize, Deserialize),
    /// A read value is wrapped. Write requests instead contain the bare JSON value.
    pub struct FieldValue {
        pub value_type: String,
        #[serde(deserialize_with = "Value::deserialize")]
        pub value: Value,
    },
    /// Linked record IDs and relationship metadata from a read.
    pub struct RelationshipValue {
        pub cardinality: String,
        pub object_type: String,
        pub values: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub directions: Option<Value>,
    },
    /// A fully readable record. Missing field/relationship maps are a protocol error,
    /// rather than evidence that a record contains no values.
    pub struct ReadableRecord {
        #[serde(deserialize_with = "nonempty_string")]
        pub id: String,
        #[serde(deserialize_with = "nonempty_string")]
        pub created_at: String,
        pub fields: BTreeMap<String, FieldValue>,
        pub relationships: BTreeMap<String, RelationshipValue>,
        pub updated_at: Option<String>,
        pub http_link: Option<String>,
        pub external_id: Option<String>,
    },
    /// Reason/name evidence supplied for a record visible by name only.
    pub struct Restriction {
        pub name: String,
        /// Known values are `NO_ACCESS` and `INHERITED`; retain future values.
        pub reason: String,
    },
    /// A single page only. The client never issues hidden pagination requests.
    pub struct ListPage<T> {
        pub data: Vec<T>,
        #[serde(deserialize_with = "api_integer")]
        /// Total positions across pages, which may exceed the number of visible results.
        pub total_count: u64,
        pub object: Option<String>,
    },
    /// Field schema for interpreting values returned by record reads.
    pub struct FieldDefinition {
        pub label: String,
        pub value_type: String,
        pub id: Option<String>,
        pub slug: Option<String>,
        pub description: Option<String>,
        pub read_only: Option<bool>,
        pub system: Option<bool>,
        #[serde(default)]
        pub type_configuration: Value,
    },
    /// Link metadata for interpreting the relationships on a record.
    pub struct RelationshipDefinition {
        pub label: String,
        pub cardinality: String,
        pub object_type: String,
        pub id: Option<String>,
        pub slug: Option<String>,
        pub description: Option<String>,
        pub read_only: Option<bool>,
        pub system: Option<bool>,
        pub directions: Option<Value>,
    },
    /// Field and relationship schemas keyed by their workspace keys.
    pub struct Definitions {
        pub object_type: String,
        pub field_definitions: BTreeMap<String, FieldDefinition>,
        pub relationship_definitions: BTreeMap<String, RelationshipDefinition>,
    },
    /// Catalog entry with a display label and a slug for API requests.
    pub struct CustomType {
        pub label: String,
        #[serde(deserialize_with = "nonempty_string")]
        pub object_type: String,
    },
    /// Custom object catalog returned by the discovery endpoint.
    pub struct CustomTypes {
        pub data: Vec<CustomType>,
    }
);

/// A readable record or the limited information returned under visibility restrictions.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Record {
    /// The caller may inspect fields and relationships.
    Readable(ReadableRecord),
    /// The service returned limited visibility information. Never infer empty values.
    Restricted {
        id: String,
        restricted: Restriction,
        #[serde(flatten)]
        extra: BTreeMap<String, Value>,
    },
}

impl Record {
    /// Return the record identifier regardless of visibility.
    pub fn id(&self) -> &str {
        match self {
            Self::Readable(record) => &record.id,
            Self::Restricted { id, .. } => id,
        }
    }

    /// Return whether the service withheld the readable field and relationship maps.
    pub fn is_restricted(&self) -> bool {
        matches!(self, Self::Restricted { .. })
    }
}

impl<'de> Deserialize<'de> for Record {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        if raw.get("restricted").is_some() {
            #[derive(Deserialize)]
            struct Restricted {
                #[serde(deserialize_with = "nonempty_string")]
                id: String,
                restricted: Restriction,
                #[serde(flatten)]
                extra: BTreeMap<String, Value>,
            }
            let record: Restricted = serde_json::from_value(raw).map_err(de::Error::custom)?;
            if record.extra.contains_key("fields") || record.extra.contains_key("relationships") {
                return Err(de::Error::custom(
                    "restricted record unexpectedly carries readable values",
                ));
            }
            Ok(Self::Restricted {
                id: record.id,
                restricted: record.restricted,
                extra: record.extra,
            })
        } else {
            serde_json::from_value(raw)
                .map(Self::Readable)
                .map_err(de::Error::custom)
        }
    }
}

/// Members are readable assignment targets and have no client mutation methods.
pub type Member = ReadableRecord;

/// One page containing readable and potentially restricted records.
pub type RecordPage = ListPage<Record>;
/// One page of workspace members.
pub type MemberPage = ListPage<Member>;

impl FieldDefinition {
    /// Recognizing metadata does not establish a resource's write permission or
    /// operation-specific serializer. The importer must enforce those separately.
    pub fn is_known_value_type(&self) -> bool {
        crate::config::DefinitionValueType::recognizes(&self.value_type)
    }
}
