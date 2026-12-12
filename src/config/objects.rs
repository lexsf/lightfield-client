use super::{include_archived, ConfigClient, ConfigResult, Patch};
use crate::client::path;
use crate::types::nonempty_string;
use crate::ApiResponse;
use reqwest::Method;
use serde::{Deserialize, Serialize};

/// Icon names accepted when authoring a custom type. The service may return newer names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CustomTypeIcon {
    Add,
    Agent,
    AlarmClock,
    Archive,
    Attachment,
    Bell,
    Book,
    Briefcase,
    Calendar,
    CameraOutline,
    ChartArea,
    ChartLine,
    ChartPie,
    Checkmark,
    ChevronRightDouble,
    CircleAdd,
    Clock,
    Code,
    Command,
    Competitors,
    Compose,
    CreditCard,
    DealValue,
    DeviceDesktop,
    Dice,
    Document,
    Download,
    Draggable,
    EmployeeBadge,
    EngagementAnalyticsAlt,
    Enrich,
    Folder,
    Funding,
    Grid,
    Hashtag,
    Help,
    Key,
    Keyboard,
    LightBulb,
    Link,
    Mail,
    MicrophoneOutline,
    Money,
    Moon,
    MultiplePagesPortrait,
    OpenQuote,
    PageLandscape,
    Paperplane,
    People,
    Phone,
    Preferences,
    Search,
    Shapes,
    Sparkle,
    SquareStack,
    Star,
    Suggestions,
    Sun,
    Table,
    TableColumn,
    Tag,
    Teams,
    ThreeDCube,
    ThreeDStack,
    VideoAlt,
    View,
    Waveform,
}

config_write_models!(
    /// Payload for registering a new workspace object type.
    pub struct CreateCustomType {
        pub slug: String,
        pub label_singular: String,
        pub label_plural: Patch<String>,
        pub description: Patch<String>,
        pub icon: Patch<CustomTypeIcon>,
    },

    /// Changes to settings on an existing custom type.
    #[derive(Default)]
    pub struct CustomTypePatch {
        pub label_singular: Option<String>,
        pub label_plural: Patch<String>,
        pub description: Patch<String>,
        pub icon: Patch<CustomTypeIcon>,
    }
);

impl CreateCustomType {
    /// Start a custom type definition with a stable slug and singular display label.
    pub fn new(slug: impl Into<String>, label_singular: impl Into<String>) -> Self {
        Self {
            slug: slug.into(),
            label_singular: label_singular.into(),
            label_plural: Patch::Omit,
            description: Patch::Omit,
            icon: Patch::Omit,
        }
    }
}

/// Workspace settings returned for a custom object type.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTypeSettings {
    #[serde(deserialize_with = "nonempty_string")]
    pub id: String,
    #[serde(deserialize_with = "nonempty_string")]
    pub slug: String,
    pub label_singular: String,
    pub label_plural: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub archived: bool,
    pub archived_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl ApiResponse<CustomTypeSettings> {
    fn for_slug(self, slug: &str) -> ConfigResult<CustomTypeSettings> {
        Ok(self.ensure(
            "returned custom type slug does not match the request",
            |settings| settings.slug == slug,
        )?)
    }
}

impl ConfigClient<'_> {
    /// Creates a type or restores the archived type with this slug, including its records.
    /// Restoration applies create defaults and leaves previously archived lists archived.
    pub async fn create_custom_type(
        &self,
        input: &CreateCustomType,
    ) -> ConfigResult<CustomTypeSettings> {
        self.post::<CustomTypeSettings>(path(["v1", "objects"]), input)
            .await?
            .for_slug(&input.slug)
    }

    /// Read settings by slug. Set `archived` to include archived types.
    pub async fn custom_type_settings(
        &self,
        slug: &str,
        archived: bool,
    ) -> ConfigResult<CustomTypeSettings> {
        self.without_body::<CustomTypeSettings>(
            Method::GET,
            path(["v1", "objects", slug, "settings"]),
            include_archived(archived),
        )
        .await?
        .for_slug(slug)
    }

    /// Apply a settings patch to the custom type identified by its slug.
    pub async fn update_custom_type_settings(
        &self,
        slug: &str,
        input: &CustomTypePatch,
    ) -> ConfigResult<CustomTypeSettings> {
        self.post::<CustomTypeSettings>(path(["v1", "objects", slug, "settings"]), input)
            .await?
            .for_slug(slug)
    }

    /// Archives the type and its active lists while retaining records.
    pub async fn archive_custom_type(&self, slug: &str) -> ConfigResult<CustomTypeSettings> {
        let response = self
            .without_body::<CustomTypeSettings>(
                Method::DELETE,
                path(["v1", "objects", slug]),
                vec![],
            )
            .await?
            .for_slug(slug)?;
        Ok(response.ensure(
            "archive response identifies the custom type as active",
            |settings| settings.archived,
        )?)
    }
}
