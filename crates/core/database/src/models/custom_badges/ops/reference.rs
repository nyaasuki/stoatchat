use revolt_result::Result;

use crate::CustomBadge;
use crate::ReferenceDb;

use super::AbstractCustomBadges;

#[async_trait]
impl AbstractCustomBadges for ReferenceDb {
    /// Insert or replace a custom badge definition
    async fn upsert_custom_badge(&self, badge: &CustomBadge) -> Result<()> {
        let mut badges = self.custom_badges.lock().await;
        badges.insert(badge.id.to_string(), badge.clone());
        Ok(())
    }

    /// Fetch a custom badge by its id
    async fn fetch_custom_badge(&self, id: &str) -> Result<CustomBadge> {
        let badges = self.custom_badges.lock().await;
        badges
            .get(id)
            .cloned()
            .ok_or_else(|| create_error!(NotFound))
    }

    /// Fetch all custom badges
    async fn fetch_custom_badges(&self) -> Result<Vec<CustomBadge>> {
        let badges = self.custom_badges.lock().await;
        let mut list: Vec<CustomBadge> = badges.values().cloned().collect();
        list.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        Ok(list)
    }

    /// Delete a custom badge and remove it from all users
    async fn delete_custom_badge(&self, id: &str) -> Result<()> {
        let mut users = self.users.lock().await;
        for user in users.values_mut() {
            if let Some(badges) = user.custom_badges.as_mut() {
                badges.retain(|badge| badge != id);
            }
        }

        let mut badges = self.custom_badges.lock().await;
        if badges.remove(id).is_some() {
            Ok(())
        } else {
            Err(create_error!(NotFound))
        }
    }
}
