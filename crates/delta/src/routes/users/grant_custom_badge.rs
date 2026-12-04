use revolt_database::{Database, User, util::reference::Reference};
use revolt_models::v0;
use revolt_result::{Result, create_error};

use rocket::{State, serde::json::Json};

/// # Grant Custom Badge
///
/// Give a custom badge to a user.
///
/// Requires a privileged account.
#[openapi(tag = "Custom Badges")]
#[put("/<target>/custom_badges/<badge_id>")]
pub async fn grant_custom_badge(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    badge_id: String,
) -> Result<Json<v0::User>> {
    if !user.privileged {
        return Err(create_error!(NotPrivileged));
    }

    // Make sure the badge exists
    let badge = db.fetch_custom_badge(&badge_id).await?;

    let mut target = target.as_user(db).await?;
    target.grant_custom_badge(db, &badge.id).await?;

    Ok(Json(target.into(db, &user).await))
}
