use revolt_database::{
    util::{permissions::DatabasePermissionQuery, reference::Reference},
    voice::{delete_voice_channel, UserVoiceChannel, VoiceClient},
    AuditLogEntryAction, Channel, Database, FieldsChannel, File, PartialChannel, SystemMessage,
    User, AMQP,
};
use revolt_models::v0;
use revolt_permissions::{calculate_channel_permissions, ChannelPermission};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use validator::Validate;

use crate::util::audit_log_reason::AuditLogReason;

/// # Edit Channel
///
/// Edit a channel object by its id.
#[openapi(tag = "Channel Information")]
#[patch("/<target>", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    amqp: &State<AMQP>,
    user: User,
    reason: AuditLogReason,
    target: Reference<'_>,
    data: Json<v0::DataEditChannel>,
) -> Result<Json<v0::Channel>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    let mut channel = target.as_channel(db).await?;
    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    calculate_channel_permissions(&mut query)
        .await
        .throw_if_lacking_channel_permission(ChannelPermission::ManageChannel)?;

    if data.name.is_none()
        && data.description.is_none()
        && data.icon.is_none()
        && data.nsfw.is_none()
        && data.owner.is_none()
        && data.voice.is_none()
        && data.slowmode.is_none()
        && data.announcement.is_none()
        && data.forum.is_none()
        && data.remove.is_empty()
    {
        return Ok(Json(channel.into()));
    }

    let remove: Vec<FieldsChannel> = data
        .remove
        .iter()
        .cloned()
        .map(Into::into)
        .collect();

    if remove.contains(&FieldsChannel::DefaultPermissions) {
        let mut proposed = channel.clone();
        proposed.remove_fields(remove.clone());
        let mut query = DatabasePermissionQuery::new(db, &user).channel(&proposed);
        if !calculate_channel_permissions(&mut query)
            .await
            .has_channel_permission(ChannelPermission::ViewChannel)
        {
            return Err(create_error!(CannotRemoveOwnChannelView));
        }
    }

    let mut partial: PartialChannel = Default::default();

    // Transfer group ownership
    if let Some(new_owner) = data.owner {
        if let Channel::Group {
            owner, recipients, ..
        } = &mut channel
        {
            // Make sure we are the owner of this group
            if owner != &user.id {
                return Err(create_error!(NotOwner));
            }

            // Ensure user is part of group
            if !recipients.contains(&new_owner) {
                return Err(create_error!(NotInGroup));
            }

            // Ensure new owner is not a bot
            let new_owner_user = db.fetch_user(&new_owner).await?;
            if new_owner_user.bot.is_some() {
                return Err(create_error!(IsBot))
            }

            // Transfer ownership
            partial.owner = Some(new_owner.to_string());
            let old_owner = std::mem::replace(owner, new_owner.to_string());

            // Notify clients
            SystemMessage::ChannelOwnershipChanged {
                from: old_owner,
                to: new_owner,
            }
        } else {
            return Err(create_error!(InvalidOperation));
        }
        .into_message(channel.id().to_string())
        .send(
            db,
            Some(amqp),
            user.as_author_for_system(),
            None,
            None,
            &channel,
            false,
        )
        .await
        .ok();
    }

    let before_channel = channel.clone();

    match &mut channel {
        Channel::Group {
            id,
            name,
            description,
            icon,
            nsfw,
            ..
        } => {
            if data.remove.contains(&v0::FieldsChannel::Icon) {
                if let Some(icon) = &icon {
                    db.mark_attachment_as_deleted(&icon.id).await?;
                }
            }

            for field in &data.remove {
                match field {
                    v0::FieldsChannel::Description => {
                        description.take();
                    }
                    v0::FieldsChannel::Icon => {
                        icon.take();
                    }
                    _ => {}
                }
            }

            if let Some(icon_id) = data.icon {
                partial.icon = Some(File::use_channel_icon(db, &icon_id, id, &user.id).await?);
                *icon = partial.icon.clone();
            }

            if let Some(new_name) = data.name {
                *name = new_name.clone();
                partial.name = Some(new_name);
            }

            if let Some(new_description) = data.description {
                partial.description = Some(new_description);
                *description = partial.description.clone();
            }

            if let Some(new_nsfw) = data.nsfw {
                *nsfw = new_nsfw;
                partial.nsfw = Some(new_nsfw);
            }

            // Send out mutation system messages.
            if let Some(name) = &partial.name {
                SystemMessage::ChannelRenamed {
                    name: name.to_string(),
                    by: user.id.clone(),
                }
                .into_message(channel.id().to_string())
                .send(
                    db,
                    Some(amqp),
                    user.as_author_for_system(),
                    None,
                    None,
                    &channel,
                    false,
                )
                .await
                .ok();
            }

            if partial.description.is_some() {
                SystemMessage::ChannelDescriptionChanged {
                    by: user.id.clone(),
                }
                .into_message(channel.id().to_string())
                .send(
                    db,
                    Some(amqp),
                    user.as_author_for_system(),
                    None,
                    None,
                    &channel,
                    false,
                )
                .await
                .ok();
            }

            if partial.icon.is_some() {
                SystemMessage::ChannelIconChanged {
                    by: user.id.clone(),
                }
                .into_message(channel.id().to_string())
                .send(
                    db,
                    Some(amqp),
                    user.as_author_for_system(),
                    None,
                    None,
                    &channel,
                    false,
                )
                .await
                .ok();
            }
        }
        Channel::TextChannel {
            id,
            name,
            description,
            icon,
            nsfw,
            voice,
            slowmode,
            announcement,
            forum,
            post,
            ..
        } => {
            // Custom fork: a post only takes slowmode and age restriction here;
            // its title and tags are edited with PATCH /channels/{id}/post
            if post.is_some()
                && (data.name.is_some()
                    || data.description.is_some()
                    || data.icon.is_some()
                    || data.voice.is_some()
                    || data.announcement.is_some()
                    || data.forum.is_some()
                    || data
                        .remove
                        .iter()
                        .any(|field| !matches!(field, v0::FieldsChannel::Slowmode)))
            {
                return Err(create_error!(InvalidOperation));
            }

            // Custom fork: forum settings only on forums (a channel can't
            // become a forum later), and forums are not voice / announcement
            if let Some(new_forum) = &data.forum {
                if forum.is_none() {
                    return Err(create_error!(InvalidOperation));
                }
                crate::util::forum::validate_forum(new_forum)?;
            }
            if forum.is_some() && (data.voice.is_some() || data.announcement == Some(true)) {
                return Err(create_error!(InvalidOperation));
            }

            // Custom fork: voice channels can't be announcement channels
            if data.announcement == Some(true)
                && (voice.is_some() || data.voice.is_some())
                && !data.remove.contains(&v0::FieldsChannel::Voice)
            {
                return Err(create_error!(InvalidOperation));
            }

            if data.remove.contains(&v0::FieldsChannel::Icon) {
                if let Some(icon) = &icon {
                    db.mark_attachment_as_deleted(&icon.id).await?;
                }
            }

            for field in &data.remove {
                match field {
                    v0::FieldsChannel::Description => {
                        description.take();
                    }
                    v0::FieldsChannel::Icon => {
                        icon.take();
                    }
                    v0::FieldsChannel::Voice => {
                        voice.take();
                    }
                    v0::FieldsChannel::Slowmode => {
                        slowmode.take();
                    }
                    _ => {}
                }
            }

            if let Some(icon_id) = data.icon {
                partial.icon = Some(File::use_channel_icon(db, &icon_id, id, &user.id).await?);
                *icon = partial.icon.clone();
            }

            if let Some(new_name) = data.name {
                *name = new_name.clone();
                partial.name = Some(new_name);
            }

            if let Some(new_description) = data.description {
                partial.description = Some(new_description);
                *description = partial.description.clone();
            }

            if let Some(new_nsfw) = data.nsfw {
                *nsfw = new_nsfw;
                partial.nsfw = Some(new_nsfw);
            }

            if let Some(new_voice) = data.voice {
                *voice = Some(new_voice.clone().into());
                partial.voice = Some(new_voice.into());
            }

            if let Some(new_slowmode) = data.slowmode {
                *slowmode = Some(new_slowmode);
                partial.slowmode = Some(new_slowmode);
            }

            if let Some(new_announcement) = data.announcement {
                *announcement = new_announcement;
                partial.announcement = Some(new_announcement);
            }

            if let Some(new_forum) = data.forum {
                *forum = Some(new_forum.clone());
                partial.forum = Some(new_forum);
            }
        }
        _ => return Err(create_error!(InvalidOperation)),
    };

    let before = if before_channel.server().is_some() {
        Some(before_channel.generate_diff(&partial, &remove))
    } else {
        None
    };

    channel.update(db, partial.clone(), remove).await?;

    if channel.voice().is_none() {
        delete_voice_channel(voice_client, &UserVoiceChannel::from_channel(&channel)).await?;
    }

    if let Some(before) = before {
        AuditLogEntryAction::ChannelEdit {
            channel: channel.id().to_string(),
            before,
            after: partial,
        }
        .insert(db, channel.server().unwrap().to_string(), reason, user.id, None)
        .await;
    };

    Ok(Json(channel.into()))
}

#[cfg(test)]
mod test {
    use std::collections::HashSet;
    use crate::{rocket, util::test::TestHarness};
    use revolt_database::{Channel};
    use revolt_models::v0::{DataCreateGroup, SystemMessage};
    use rocket::http::{ContentType, Header, Status};
    use revolt_database::events::client::EventV1;
    use crate::util::test::PubSubTestHelper;

    #[rocket::async_test]
    async fn success_transfer_group_owner() {
        let harness = TestHarness::new().await;
        let (_, session, mut user) = harness.new_user().await;
        let (_, _, mut other_user) = harness.new_user().await;

        // Create a group chat
        let group = Channel::create_group(
            &harness.db,
            DataCreateGroup {
                users: HashSet::from([other_user.id.clone()]),
                ..Default::default()
            },
            user.id.clone(),
        )
            .await
            .expect("`Channel`");

        let mut pubsub = PubSubTestHelper::new(group.id()).await;

        // Make other user the owner
        let owner_response = harness
            .client
            .patch(format!("/channels/{}", group.id()))
            .header(ContentType::JSON)
            .header(Header::new("X-Session-Token", session.token.clone()))
            .body(
                json!({
                    "owner": other_user.id,
                })
                    .to_string(),
            )
            .dispatch()
            .await;

        assert_eq!(owner_response.status(), Status::Ok);
        drop(owner_response);

        pubsub
            .wait_for_event(|event| match event {
                EventV1::Message(message) => match &message.system {
                    Some(SystemMessage::ChannelOwnershipChanged { from, to }) => {
                        assert_eq!(from, &user.id);
                        assert_eq!(to, &other_user.id);

                        true
                    }
                    _ => false,
                },
                _ => false,
            })
            .await;
    }

    #[rocket::async_test]
    async fn fail_transfer_owner_to_bot() {
        let harness = TestHarness::new().await;
        let (_, session, mut user) = harness.new_user().await;
        let (_, mut bot_user) = harness.new_bot(&user).await;

        // Create a group chat
        let group = Channel::create_group(
            &harness.db,
            DataCreateGroup {
                users: HashSet::from([bot_user.id.clone()]),
                ..Default::default()
            },
            user.id.clone(),
        )
            .await
            .expect("`Channel`");

        // Make bot the owner
        let owner_response = harness
            .client
            .patch(format!("/channels/{}", group.id()))
            .header(ContentType::JSON)
            .header(Header::new("X-Session-Token", session.token.clone()))
            .body(
                json!({
                    "owner": bot_user.id,
                })
                    .to_string(),
            )
            .dispatch()
            .await;

        assert_eq!(owner_response.status(), Status::BadRequest);
        drop(owner_response);
    }

    /// Custom fork: announcement channels are a flag on text channels
    #[rocket::async_test]
    async fn announcement_flag_create_edit_and_voice() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (server, _) = harness.new_server(&user).await;
        revolt_database::Member::create(&harness.db, &server, &user, None)
            .await
            .expect("owner member");

        // Create a text channel marked as announcement
        let response = harness
            .client
            .post(format!("/servers/{}/channels", server.id))
            .header(ContentType::JSON)
            .header(Header::new("X-Session-Token", session.token.clone()))
            .body(json!({ "name": "公告", "announcement": true }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let created: serde_json::Value = response.into_json().await.expect("channel json");
        assert_eq!(created["announcement"], json!(true));
        let id = created["_id"].as_str().expect("id").to_string();

        // Turn it off: the field disappears from the object
        let response = harness
            .client
            .patch(format!("/channels/{id}"))
            .header(ContentType::JSON)
            .header(Header::new("X-Session-Token", session.token.clone()))
            .body(json!({ "announcement": false }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let edited: serde_json::Value = response.into_json().await.expect("channel json");
        assert!(edited.get("announcement").is_none());
        let stored = harness.db.fetch_channel(&id).await.expect("channel");
        assert!(matches!(stored, Channel::TextChannel { announcement: false, .. }));

        // A voice channel can't be created as or turned into an announcement channel
        let response = harness
            .client
            .post(format!("/servers/{}/channels", server.id))
            .header(ContentType::JSON)
            .header(Header::new("X-Session-Token", session.token.clone()))
            .body(json!({ "type": "Voice", "name": "开黑", "announcement": true }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let voice: serde_json::Value = response.into_json().await.expect("channel json");
        assert!(voice.get("announcement").is_none());
        let voice_id = voice["_id"].as_str().expect("id").to_string();

        let response = harness
            .client
            .patch(format!("/channels/{voice_id}"))
            .header(ContentType::JSON)
            .header(Header::new("X-Session-Token", session.token.clone()))
            .body(json!({ "announcement": true }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest);
    }
}
