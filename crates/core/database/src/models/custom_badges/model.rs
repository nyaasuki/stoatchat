//! Custom badges (fork addition)
//!
//! Instance-wide badge definitions which administrators can grant to users,
//! in addition to the built-in `badges` bitfield. Users reference badges by id
//! through `User::custom_badges`.

use once_cell::sync::Lazy;
use regex::Regex;
use revolt_result::Result;

use crate::{Database, PartialUser, User};

/// Valid custom badge ids: lowercase letters, digits, `_` and `-`
pub static RE_CUSTOM_BADGE_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[a-z0-9_-]{1,32}$").unwrap());

auto_derived!(
    /// Custom badge definition
    pub struct CustomBadge {
        /// Unique id (slug), e.g. `sakura`
        #[serde(rename = "_id")]
        pub id: String,
        /// Display name
        pub name: String,
        /// Description shown on hover
        #[serde(skip_serializing_if = "Option::is_none")]
        pub description: Option<String>,
        /// Icon URL, used when the client has no built-in artwork for this id
        #[serde(skip_serializing_if = "Option::is_none")]
        pub icon_url: Option<String>,
        /// Sort order, lower comes first
        #[serde(default)]
        pub order: i32,
    }
);

impl CustomBadge {
    /// Create or replace this badge definition
    pub async fn save(&self, db: &Database) -> Result<()> {
        db.upsert_custom_badge(self).await
    }

    /// Delete this badge definition and take it away from every user
    pub async fn delete(self, db: &Database) -> Result<()> {
        db.delete_custom_badge(&self.id).await
    }
}

impl User {
    /// Grant a custom badge to this user
    pub async fn grant_custom_badge(&mut self, db: &Database, badge_id: &str) -> Result<()> {
        let mut badges = self.custom_badges.clone().unwrap_or_default();
        if badges.iter().any(|id| id == badge_id) {
            return Err(create_error!(NoEffect));
        }

        badges.push(badge_id.to_string());
        self.update(
            db,
            PartialUser {
                custom_badges: Some(badges),
                ..Default::default()
            },
            vec![],
        )
        .await
    }

    /// Revoke a custom badge from this user
    pub async fn revoke_custom_badge(&mut self, db: &Database, badge_id: &str) -> Result<()> {
        let mut badges = self.custom_badges.clone().unwrap_or_default();
        let before = badges.len();
        badges.retain(|id| id != badge_id);
        if badges.len() == before {
            return Err(create_error!(NoEffect));
        }

        self.update(
            db,
            PartialUser {
                custom_badges: Some(badges),
                ..Default::default()
            },
            vec![],
        )
        .await
    }
}
