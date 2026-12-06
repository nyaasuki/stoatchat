use revolt_database::iso8601_timestamp::Timestamp;
use revolt_database::FieldsUser;
use revolt_database::{util::reference::Reference, Database, File, PartialUser, Presence, User};
use revolt_models::v0;
use revolt_result::{create_error, Result};
use rocket::serde::json::Json;
use rocket::State;
use validator::Validate;

/// # Edit User
///
/// Edit currently authenticated user.
#[openapi(tag = "User Information")]
#[patch("/<target>", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    mut user: User,
    target: Reference<'_>,
    data: Json<v0::DataEditUser>,
) -> Result<Json<v0::User>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    // Filter out invalid edit fields
    if !user.privileged && (data.badges.is_some() || data.flags.is_some()) {
        return Err(create_error!(NotPrivileged));
    }

    // If we want to edit a different user than self, ensure we have
    // permissions and subsequently replace the user in question
    if target.id != "@me" && target.id != user.id {
        let target_user = target.as_user(db).await?;
        let is_bot_owner = target_user
            .bot
            .as_ref()
            .map(|bot| bot.owner == user.id)
            .unwrap_or_default();

        if !is_bot_owner && !user.privileged {
            return Err(create_error!(NotPrivileged));
        }

        user = target_user;
    }

    // `User::update` compares the status before and after the change (to tell
    // others when the user goes invisible or comes back), so keep the original
    // to hand back before calling it; the steps below edit `user` in place.
    let original_status = user.status.clone();

    // Exit out early if nothing is changed
    if data.display_name.is_none()
        && data.pronouns.is_none()
        && data.status.is_none()
        && data.profile.is_none()
        && data.avatar.is_none()
        && data.badges.is_none()
        && data.flags.is_none()
        && data.remove.is_empty()
    {
        return Ok(Json(user.into_self(false).await));
    }

    // 1. Remove fields from object
    if data.remove.contains(&v0::FieldsUser::Avatar) {
        if let Some(avatar) = &user.avatar {
            db.mark_attachment_as_deleted(&avatar.id).await?;
        }
    }

    if data.remove.contains(&v0::FieldsUser::ProfileBackground) {
        if let Some(profile) = &user.profile {
            if let Some(background) = &profile.background {
                db.mark_attachment_as_deleted(&background.id).await?;
            }
        }
    }

    for field in &data.remove {
        let field: FieldsUser = field.clone().into();
        user.remove_field(&field);
    }

    let mut partial: PartialUser = PartialUser {
        display_name: data.display_name,
        pronouns: data.pronouns,
        badges: data.badges,
        flags: data.flags,
        ..Default::default()
    };

    // 2. Apply new avatar
    if let Some(avatar) = data.avatar {
        partial.avatar = Some(File::use_user_avatar(db, &avatar, &user.id, &user.id).await?);
    }

    // 3. Apply new status
    if let Some(status) = data.status {
        let mut new_status = user.status.take().unwrap_or_default();
        if let Some(text) = status.text {
            new_status.text = Some(text);
        }

        if let Some(presence) = status.presence {
            new_status.presence = Some(presence.into());
        }

        if let Some(mut activity) = status.activity {
            // Default the start time to now if the client didn't provide one
            if activity.started_at.is_none() {
                activity.started_at = Some(Timestamp::now_utc());
            }

            new_status.activity = Some(activity.into());
        }

        // Never broadcast an activity while appearing offline
        if new_status.presence == Some(Presence::Invisible) {
            new_status.activity = None;
        }

        partial.status = Some(new_status);
    }

    // 4. Apply new profile
    if let Some(profile) = data.profile {
        let mut new_profile = user.profile.take().unwrap_or_default();
        if let Some(content) = profile.content {
            new_profile.content = Some(content);
        }

        if let Some(background) = profile.background {
            new_profile.background =
                Some(File::use_background(db, &background, &user.id, &user.id).await?);
        }

        partial.profile = Some(new_profile);
    }

    user.status = original_status;
    user.update(
        db,
        partial,
        data.remove.into_iter().map(Into::into).collect(),
    )
    .await?;

    Ok(Json(user.into_self(false).await))
}

#[cfg(test)]
mod test {
    use crate::util::test::TestHarness;
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};

    #[rocket::async_test]
    async fn set_and_clear_activity() {
        let harness = TestHarness::new().await;
        let (_, session, _) = harness.new_user().await;

        let response = harness
            .client
            .patch("/users/@me")
            .header(Header::new("x-session-token", session.token.to_string()))
            .header(ContentType::JSON)
            .body(
                json!({
                    "status": {
                        "text": "hello",
                        "activity": {
                            "name": "Stardew Valley",
                            "application_id": "steam:413150",
                            "icon_url": "https://example.com/icon.png"
                        }
                    }
                })
                .to_string(),
            )
            .dispatch()
            .await;

        assert_eq!(response.status(), Status::Ok);
        let user: v0::User = response.into_json().await.expect("`User`");
        let status = user.status.expect("status");
        let activity = status.activity.expect("activity");
        assert_eq!(activity.name, "Stardew Valley");
        assert_eq!(activity.activity_type, v0::ActivityType::Playing);
        assert!(activity.started_at.is_some(), "start time defaults to now");
        assert_eq!(status.text.as_deref(), Some("hello"));

        // Editing the status text keeps the activity
        let response = harness
            .client
            .patch("/users/@me")
            .header(Header::new("x-session-token", session.token.to_string()))
            .header(ContentType::JSON)
            .body(json!({ "status": { "text": "brb" } }).to_string())
            .dispatch()
            .await;
        let user: v0::User = response.into_json().await.expect("`User`");
        assert!(user.status.unwrap().activity.is_some());

        // Clearing the activity keeps the status text
        let response = harness
            .client
            .patch("/users/@me")
            .header(Header::new("x-session-token", session.token.to_string()))
            .header(ContentType::JSON)
            .body(json!({ "remove": ["StatusActivity"] }).to_string())
            .dispatch()
            .await;

        assert_eq!(response.status(), Status::Ok);
        let user: v0::User = response.into_json().await.expect("`User`");
        let status = user.status.expect("status");
        assert!(status.activity.is_none());
        assert_eq!(status.text.as_deref(), Some("brb"));
    }

    #[rocket::async_test]
    async fn reject_invalid_activity() {
        let harness = TestHarness::new().await;
        let (_, session, _) = harness.new_user().await;

        for activity in [
            json!({ "name": "" }),
            json!({ "name": "Game", "icon_url": "http://insecure.example.com/a.png" }),
            json!({ "name": "x".repeat(129) }),
        ] {
            let response = harness
                .client
                .patch("/users/@me")
                .header(Header::new("x-session-token", session.token.to_string()))
                .header(ContentType::JSON)
                .body(json!({ "status": { "activity": activity } }).to_string())
                .dispatch()
                .await;

            assert_eq!(response.status(), Status::BadRequest);
        }
    }

    #[rocket::async_test]
    async fn invisible_drops_activity() {
        let harness = TestHarness::new().await;
        let (_, session, _) = harness.new_user().await;

        let response = harness
            .client
            .patch("/users/@me")
            .header(Header::new("x-session-token", session.token.to_string()))
            .header(ContentType::JSON)
            .body(
                json!({
                    "status": {
                        "presence": "Invisible",
                        "activity": { "name": "Secret Game" }
                    }
                })
                .to_string(),
            )
            .dispatch()
            .await;

        assert_eq!(response.status(), Status::Ok);
        let user: v0::User = response.into_json().await.expect("`User`");
        assert!(user.status.and_then(|status| status.activity).is_none());
    }

    #[rocket::async_test]
    async fn activity_hidden_from_others_while_offline() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, _, other) = harness.new_user().await;

        harness
            .client
            .patch("/users/@me")
            .header(Header::new("x-session-token", session.token.to_string()))
            .header(ContentType::JSON)
            .body(json!({ "status": { "text": "hi", "activity": { "name": "Game" } } }).to_string())
            .dispatch()
            .await;

        let stored = harness.db.fetch_user(&user.id).await.expect("`User`");

        // Visible while online
        let seen = stored.clone().into_known(&other, true).await;
        assert!(seen.status.and_then(|status| status.activity).is_some());

        // Hidden while offline, but the status text stays
        let seen = stored.into_known(&other, false).await;
        let status = seen.status.expect("status");
        assert!(status.activity.is_none());
        assert_eq!(status.text.as_deref(), Some("hi"));
    }
}
