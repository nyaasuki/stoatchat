use revolt_database::{Database, User, util::reference::Reference};
use revolt_models::v0;
use revolt_result::{Result, create_error};

use rocket::{State, serde::json::Json};

/// # Revoke Custom Badge
///
/// Take a custom badge away from a user.
///
/// Requires a privileged account.
#[openapi(tag = "Custom Badges")]
#[delete("/<target>/custom_badges/<badge_id>")]
pub async fn revoke_custom_badge(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    badge_id: String,
) -> Result<Json<v0::User>> {
    if !user.privileged {
        return Err(create_error!(NotPrivileged));
    }

    let mut target = target.as_user(db).await?;
    target.revoke_custom_badge(db, &badge_id).await?;

    Ok(Json(target.into(db, &user).await))
}
