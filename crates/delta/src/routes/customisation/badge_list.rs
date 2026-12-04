use revolt_database::Database;
use revolt_models::v0;
use revolt_result::Result;

use rocket::{State, serde::json::Json};

/// # List Custom Badges
///
/// Fetch all custom badges defined on this instance.
#[openapi(tag = "Custom Badges")]
#[get("/badges")]
pub async fn list_custom_badges(db: &State<Database>) -> Result<Json<Vec<v0::CustomBadge>>> {
    Ok(Json(
        db.fetch_custom_badges()
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}
