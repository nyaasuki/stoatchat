use bson::Document;
use futures::StreamExt;
use revolt_result::Result;

use crate::CustomBadge;
use crate::MongoDb;

use super::AbstractCustomBadges;

static COL: &str = "custom_badges";

#[async_trait]
impl AbstractCustomBadges for MongoDb {
    /// Insert or replace a custom badge definition
    async fn upsert_custom_badge(&self, badge: &CustomBadge) -> Result<()> {
        self.col::<CustomBadge>(COL)
            .replace_one(doc! { "_id": &badge.id }, badge)
            .upsert(true)
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("replace_one", COL))
    }

    /// Fetch a custom badge by its id
    async fn fetch_custom_badge(&self, id: &str) -> Result<CustomBadge> {
        query!(self, find_one_by_id, COL, id)?.ok_or_else(|| create_error!(NotFound))
    }

    /// Fetch all custom badges
    async fn fetch_custom_badges(&self) -> Result<Vec<CustomBadge>> {
        Ok(self
            .col::<CustomBadge>(COL)
            .find(doc! {})
            .sort(doc! { "order": 1, "_id": 1 })
            .await
            .map_err(|_| create_database_error!("find", COL))?
            .filter_map(|doc| async move { doc.ok() })
            .collect()
            .await)
    }

    /// Delete a custom badge and remove it from all users
    async fn delete_custom_badge(&self, id: &str) -> Result<()> {
        self.col::<Document>("users")
            .update_many(
                doc! { "custom_badges": id },
                doc! { "$pull": { "custom_badges": id } },
            )
            .await
            .map_err(|_| create_database_error!("update_many", "users"))?;

        self.col::<Document>(COL)
            .delete_one(doc! { "_id": id })
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("delete_one", COL))
    }
}
