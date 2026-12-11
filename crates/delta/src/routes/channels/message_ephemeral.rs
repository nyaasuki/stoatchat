use revolt_config::config;
use revolt_database::{
    events::client::EventV1, util::reference::Reference, Database, Message, User,
};
use revolt_models::v0;
use revolt_permissions::ChannelPermission;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use rocket_empty::EmptyResponse;
use ulid::Ulid;
use validator::Validate;

use crate::util::interactions::{
    can_see_channel, load_ephemeral, load_interaction, mark_interaction_answered, permissions_of,
    store_ephemeral, StoredEphemeral,
};

/// # Send Private Message
///
/// Bots only. Shows a message in this channel to one user only
/// ("only you can see this"). The message is not stored: it can't be
/// fetched, edited, replied to or reacted to, and it disappears when the
/// user reloads.
///
/// Give `interaction` (from a `CommandInvoke` event, valid 15 minutes) to
/// answer a slash command; the user defaults to whoever ran it. Without
/// `interaction`, `user` is required and must be able to see the channel.
/// (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/ephemeral", data = "<data>")]
pub async fn send_ephemeral(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataEphemeralMessage>,
) -> Result<Json<v0::EphemeralMessage>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    if user.bot.is_none() {
        return Err(create_error!(IsNotBot));
    }

    let channel = target.as_channel(db).await?;
    let permissions = permissions_of(db, &channel, &user)
        .await?
        .ok_or_else(|| create_error!(NotFound))?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::SendMessage)?;

    if data.embeds.as_ref().is_some_and(|e| !e.is_empty()) {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::SendEmbeds)?;
    }

    // Who sees it, and which command it answers
    let (target_id, stored) = match &data.interaction {
        Some(id) => {
            let stored = load_interaction(id)
                .await?
                .filter(|s| s.bot == user.id && s.channel == channel.id())
                .ok_or_else(|| create_error!(UnknownInteraction))?;

            if data.user.as_ref().is_some_and(|u| u != &stored.user) {
                return Err(create_error!(InvalidOperation));
            }

            (stored.user.clone(), Some(stored))
        }
        None => (
            data.user.clone().ok_or_else(|| create_error!(InvalidOperation))?,
            None,
        ),
    };

    let target_user = db
        .fetch_user(&target_id)
        .await
        .map_err(|_| create_error!(UnknownUser))?;
    if target_user.bot.is_some() || !can_see_channel(db, &channel, &target_user).await? {
        return Err(create_error!(UnknownUser));
    }

    let text_embeds = check_body(&user, data.content.as_ref(), data.embeds).await?;

    let author = user
        .clone()
        .into_known_static(revolt_presence::is_online(&user.id).await)
        .await;

    let ephemeral = v0::EphemeralMessage {
        message: v0::Message {
            id: Ulid::new().to_string(),
            nonce: None,
            channel: channel.id().to_string(),
            author: user.id.clone(),
            user: Some(author),
            member: None,
            webhook: None,
            content: data.content,
            system: None,
            attachments: None,
            edited: None,
            embeds: if text_embeds.is_empty() {
                None
            } else {
                Some(text_embeds)
            },
            mentions: None,
            role_mentions: None,
            replies: None,
            reactions: Default::default(),
            interactions: Default::default(),
            masquerade: None,
            pinned: None,
            components: None,
            interaction: None,
            flags: 0,
        },
        interaction: data.interaction,
        kind: stored.as_ref().map(|s| s.kind),
        command: stored.map(|s| s.command),
    };

    if let Some(id) = &ephemeral.interaction {
        mark_interaction_answered(id).await?;
    }

    // The bot may edit it for 15 minutes
    store_ephemeral(
        &ephemeral.message.id,
        &StoredEphemeral {
            bot: user.id.clone(),
            user: target_user.id.clone(),
            channel: channel.id().to_string(),
        },
    )
    .await?;

    // Not stored anywhere, so leave a trace (no content) for moderation
    log::info!(
        "ephemeral message {} from bot {} to user {} in channel {} (interaction: {})",
        ephemeral.message.id,
        user.id,
        target_user.id,
        channel.id(),
        ephemeral.interaction.as_deref().unwrap_or("none")
    );

    EventV1::EphemeralMessage(ephemeral.clone())
        .p(target_user.id.clone())
        .await;

    Ok(Json(ephemeral))
}

/// Check content and embeds against the same limits as a normal message and
/// turn the embeds into text embeds
async fn check_body(
    user: &User,
    content: Option<&String>,
    embeds: Option<Vec<v0::SendableEmbed>>,
) -> Result<Vec<v0::Embed>> {
    let embeds = embeds.unwrap_or_default();
    let config = config().await;
    Message::validate_sum(&content.cloned(), &embeds, user.limits().await.message_length)?;

    if content.is_none_or(|c| c.is_empty()) && embeds.is_empty() {
        return Err(create_error!(EmptyMessage));
    }

    if embeds.len() > config.features.limits.global.message_embeds {
        return Err(create_error!(TooManyEmbeds {
            max: config.features.limits.global.message_embeds,
        }));
    }

    let mut text_embeds = Vec::with_capacity(embeds.len());
    for embed in embeds {
        // Media would have to be bound to a stored message
        if embed.media.is_some() {
            return Err(create_error!(InvalidProperty));
        }

        text_embeds.push(v0::Embed::Text(v0::Text {
            icon_url: embed.icon_url,
            url: embed.url,
            title: embed.title,
            description: embed.description,
            media: None,
            colour: embed.colour,
        }));
    }

    Ok(text_embeds)
}

/// # Edit Private Message
///
/// Bots only. Replaces the content and embeds of a private message this bot
/// sent in the last 15 minutes, for example to turn "working on it…" into
/// the result. Only the user who sees it gets the change. (Custom fork.)
#[openapi(tag = "Bots")]
#[patch("/<target>/ephemeral/<msg>", data = "<data>")]
pub async fn edit_ephemeral(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    msg: &str,
    data: Json<v0::DataEditEphemeral>,
) -> Result<Json<v0::EphemeralMessageUpdate>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    if user.bot.is_none() {
        return Err(create_error!(IsNotBot));
    }

    let channel = target.as_channel(db).await?;
    let stored = load_ephemeral(msg)
        .await?
        .filter(|s| s.bot == user.id && s.channel == channel.id())
        .ok_or_else(|| create_error!(NotFound))?;

    let permissions = permissions_of(db, &channel, &user)
        .await?
        .ok_or_else(|| create_error!(NotFound))?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::SendMessage)?;
    if data.embeds.as_ref().is_some_and(|e| !e.is_empty()) {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::SendEmbeds)?;
    }

    let text_embeds = check_body(&user, data.content.as_ref(), data.embeds).await?;

    let update = v0::EphemeralMessageUpdate {
        id: msg.to_string(),
        channel: channel.id().to_string(),
        content: data.content,
        embeds: if text_embeds.is_empty() {
            None
        } else {
            Some(text_embeds)
        },
    };

    EventV1::EphemeralMessageUpdate(update.clone())
        .p(stored.user)
        .await;

    Ok(Json(update))
}

/// # Defer Interaction
///
/// Bots only. Tells the user who ran the command or clicked that the bot is
/// working on it, so their client keeps waiting (up to 15 minutes) instead of
/// saying the bot didn't answer. Answer later with a private reply, a public
/// reply or an edit, as usual. (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/interactions/<id>/defer")]
pub async fn defer_interaction(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    id: &str,
) -> Result<EmptyResponse> {
    if user.bot.is_none() {
        return Err(create_error!(IsNotBot));
    }

    let channel = target.as_channel(db).await?;
    let stored = load_interaction(id)
        .await?
        .filter(|s| s.bot == user.id && s.channel == channel.id())
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    mark_interaction_answered(id).await?;

    EventV1::InteractionDeferred(v0::InteractionDeferred {
        id: id.to_string(),
        channel: channel.id().to_string(),
    })
    .p(stored.user)
    .await;

    Ok(EmptyResponse)
}

#[cfg(test)]
mod test {
    use crate::{
        rocket,
        util::{
            interactions::{store_interaction, StoredInteraction},
            test::{PubSubTestHelper, TestHarness},
        },
    };
    use revolt_database::{events::client::EventV1, Member};
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};
    use serde_json::json;

    #[rocket::async_test]
    async fn private_reply() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, _, member_user) = harness.new_user().await;
        let (_, _, outsider) = harness.new_user().await;
        let (server, channels) = harness.new_server(&user).await;
        let channel = &channels[0];

        let (bot, bot_user) = harness.new_bot(&user).await;
        Member::create(&harness.db, &server, &bot_user, Some(channels.clone()))
            .await
            .unwrap();
        Member::create(&harness.db, &server, &member_user, Some(channels.clone()))
            .await
            .unwrap();

        let send = |token_header: Header<'static>, body: serde_json::Value| {
            let client = &harness.client;
            let path = format!("/channels/{}/ephemeral", channel.id());
            async move {
                client
                    .post(path)
                    .header(token_header)
                    .header(ContentType::JSON)
                    .body(body.to_string())
                    .dispatch()
                    .await
            }
        };
        let bot_header = || Header::new("x-bot-token", bot.token.clone());

        // Users can't send private messages
        let response = send(
            Header::new("x-session-token", session.token.clone()),
            json!({ "user": member_user.id, "content": "hi" }),
        )
        .await;
        assert_eq!(response.status(), Status::BadRequest);

        // Not to someone outside the server, not empty, not without a target
        for body in [
            json!({ "user": outsider.id, "content": "hi" }),
            json!({ "user": member_user.id }),
            json!({ "content": "hi" }),
            json!({ "user": member_user.id, "embeds": [{ "media": "x" }] }),
            json!({ "interaction": "01UNKNOWN", "content": "hi" }),
        ] {
            let response = send(bot_header(), body.clone()).await;
            assert_ne!(response.status(), Status::Ok, "{body}");
        }

        // Plain private message
        let mut member_topic = PubSubTestHelper::new(&format!("{}!", member_user.id)).await;
        let response = send(
            bot_header(),
            json!({ "user": member_user.id, "content": "only you", "embeds": [{ "title": "t" }] }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let event = member_topic
            .wait_for_event(|e| matches!(e, EventV1::EphemeralMessage(..)))
            .await;
        let EventV1::EphemeralMessage(eph) = event else {
            unreachable!()
        };
        assert_eq!(eph.message.content.as_deref(), Some("only you"));
        assert_eq!(eph.message.author, bot.id);
        assert!(eph.command.is_none());
        assert!(harness.db.fetch_message(&eph.message.id).await.is_err());

        // Answering an interaction fills in the user and command
        store_interaction(
            "01INTERACTIONTEST00000000",
            &StoredInteraction {
                bot: bot.id.clone(),
                user: member_user.id.clone(),
                channel: channel.id().to_string(),
                command: "open".into(),
                kind: v0::InteractionKind::Command,
                message: None,
            },
        )
        .await
        .unwrap();

        let response = send(
            bot_header(),
            json!({ "interaction": "01INTERACTIONTEST00000000", "content": "done" }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let reply: v0::EphemeralMessage = response.into_json().await.unwrap();
        assert_eq!(reply.command.as_deref(), Some("open"));

        // ...but not redirected to someone else
        let response = send(
            bot_header(),
            json!({ "interaction": "01INTERACTIONTEST00000000", "user": user.id, "content": "x" }),
        )
        .await;
        assert_ne!(response.status(), Status::Ok);
    }
}
