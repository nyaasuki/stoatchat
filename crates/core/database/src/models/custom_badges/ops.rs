use revolt_result::Result;

use crate::CustomBadge;

#[cfg(feature = "mongodb")]
mod mongodb;
mod reference;

#[async_trait]
pub trait AbstractCustomBadges: Sync + Send {
    /// Insert or replace a custom badge definition
    async fn upsert_custom_badge(&self, badge: &CustomBadge) -> Result<()>;

    /// Fetch a custom badge by its id
    async fn fetch_custom_badge(&self, id: &str) -> Result<CustomBadge>;

    /// Fetch all custom badges
    async fn fetch_custom_badges(&self) -> Result<Vec<CustomBadge>>;

    /// Delete a custom badge and remove it from all users
    async fn delete_custom_badge(&self, id: &str) -> Result<()>;
}
