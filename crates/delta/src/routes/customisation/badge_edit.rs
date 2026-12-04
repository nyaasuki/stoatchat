use revolt_database::{CustomBadge, Database, RE_CUSTOM_BADGE_ID, User};
use revolt_models::v0;
use revolt_result::{Result, create_error};

use rocket::{State, serde::json::Json};
use validator::Validate;

/// # Create or Edit Custom Badge
///
/// Create a custom badge, or replace an existing one with the same id.
///
/// Requires a privileged account.
#[openapi(tag = "Custom Badges")]
#[put("/badges/<badge_id>", data = "<data>")]
pub async fn edit_custom_badge(
    db: &State<Database>,
    user: User,
    badge_id: String,
    data: Json<v0::DataEditCustomBadge>,
) -> Result<Json<v0::CustomBadge>> {
    if !user.privileged {
        return Err(create_error!(NotPrivileged));
    }

    if !RE_CUSTOM_BADGE_ID.is_match(&badge_id) {
        return Err(create_error!(InvalidProperty));
    }

    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    let badge = CustomBadge {
        id: badge_id,
        name: data.name,
        description: data.description,
        icon_url: data.icon_url,
        order: data.order.unwrap_or_default(),
    };

    badge.save(db).await?;
    Ok(Json(badge.into()))
}

#[cfg(test)]
mod test {
    use crate::util::test::TestHarness;
    use revolt_database::PartialUser;
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};

    #[rocket::async_test]
    async fn custom_badge_lifecycle() {
        let harness = TestHarness::new().await;
        let (_, admin_session, mut admin) = harness.new_user().await;
        let (_, user_session, user) = harness.new_user().await;

        admin
            .update(
                &harness.db,
                PartialUser {
                    privileged: Some(true),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .expect("made privileged");

        let badge_id = format!("sakura_{}", TestHarness::rand_string().to_lowercase());
        let body = json!({
            "name": "樱花",
            "description": "Early tester",
            "icon_url": "https://example.com/sakura.png",
            "order": 1
        })
        .to_string();

        // Regular users can't create badges
        let response = harness
            .client
            .put(format!("/custom/badges/{badge_id}"))
            .header(Header::new(
                "x-session-token",
                user_session.token.to_string(),
            ))
            .header(ContentType::JSON)
            .body(body.clone())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Forbidden);

        // Invalid id
        let response = harness
            .client
            .put("/custom/badges/Not%20Valid")
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .header(ContentType::JSON)
            .body(body.clone())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest);

        // Create
        let response = harness
            .client
            .put(format!("/custom/badges/{badge_id}"))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .header(ContentType::JSON)
            .body(body.clone())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let badge: v0::CustomBadge = response.into_json().await.expect("`CustomBadge`");
        assert_eq!(badge.id, badge_id);
        assert_eq!(badge.name, "樱花");

        // List (no authentication needed)
        let response = harness.client.get("/custom/badges").dispatch().await;
        assert_eq!(response.status(), Status::Ok);
        let badges: Vec<v0::CustomBadge> = response.into_json().await.expect("list");
        assert!(badges.iter().any(|badge| badge.id == badge_id));

        // Grant
        let response = harness
            .client
            .put(format!("/users/{}/custom_badges/{badge_id}", user.id))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let granted: v0::User = response.into_json().await.expect("`User`");
        assert_eq!(granted.custom_badges, vec![badge_id.clone()]);

        // Granting twice has no effect
        let response = harness
            .client
            .put(format!("/users/{}/custom_badges/{badge_id}", user.id))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest);

        // Unknown badges can't be granted
        let response = harness
            .client
            .put(format!("/users/{}/custom_badges/does_not_exist", user.id))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NotFound);

        // Regular users can't grant badges
        let response = harness
            .client
            .put(format!("/users/{}/custom_badges/{badge_id}", user.id))
            .header(Header::new(
                "x-session-token",
                user_session.token.to_string(),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Forbidden);

        // Other users see the badge
        let response = harness
            .client
            .get(format!("/users/{}", user.id))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .dispatch()
            .await;
        let fetched: v0::User = response.into_json().await.expect("`User`");
        assert_eq!(fetched.custom_badges, vec![badge_id.clone()]);

        // Deleting the badge removes it from users
        let response = harness
            .client
            .delete(format!("/custom/badges/{badge_id}"))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NoContent);

        let fetched = harness.db.fetch_user(&user.id).await.expect("`User`");
        assert!(fetched.custom_badges.unwrap_or_default().is_empty());

        // Revoking now has no effect
        let response = harness
            .client
            .delete(format!("/users/{}/custom_badges/{badge_id}", user.id))
            .header(Header::new(
                "x-session-token",
                admin_session.token.to_string(),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest);
    }
}
