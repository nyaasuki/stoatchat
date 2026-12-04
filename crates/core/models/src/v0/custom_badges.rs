//! Custom badges (fork addition)

#[cfg(feature = "validator")]
use validator::Validate;

#[cfg(feature = "validator")]
use super::RE_HTTPS_URL;

auto_derived!(
    /// Custom badge definition
    ///
    /// Clients should prefer built-in artwork for well-known ids and fall
    /// back to `icon_url` otherwise.
    pub struct CustomBadge {
        /// Unique id (slug), e.g. `sakura`
        #[cfg_attr(feature = "serde", serde(rename = "_id"))]
        pub id: String,
        /// Display name
        pub name: String,
        /// Description shown on hover
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub description: Option<String>,
        /// Icon URL
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub icon_url: Option<String>,
        /// Sort order, lower comes first
        #[cfg_attr(feature = "serde", serde(default))]
        pub order: i32,
    }

    /// Create or replace a custom badge
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataEditCustomBadge {
        /// Display name
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub name: String,
        /// Description shown on hover
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 128)))]
        #[cfg_attr(feature = "serde", serde(default))]
        pub description: Option<String>,
        /// Icon URL (https only)
        #[cfg_attr(
            feature = "validator",
            validate(length(min = 1, max = 512), regex = "RE_HTTPS_URL")
        )]
        #[cfg_attr(feature = "serde", serde(default))]
        pub icon_url: Option<String>,
        /// Sort order, lower comes first
        #[cfg_attr(feature = "serde", serde(default))]
        pub order: Option<i32>,
    }
);
