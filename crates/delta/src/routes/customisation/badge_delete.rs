use revolt_database::{Database, User};
use revolt_result::{Result, create_error};

use rocket::State;
use rocket_empty::EmptyResponse;

/// # Delete Custom Badge
///
/// Delete a custom badge and take it away from every user who has it.
///
/// Requires a privileged account.
#[openapi(tag = "Custom Badges")]
#[delete("/badges/<badge_id>")]
pub async fn delete_custom_badge(
    db: &State<Database>,
    user: User,
    badge_id: String,
) -> Result<EmptyResponse> {
    if !user.privileged {
        return Err(create_error!(NotPrivileged));
    }

    db.fetch_custom_badge(&badge_id).await?.delete(db).await?;
    Ok(EmptyResponse)
}
