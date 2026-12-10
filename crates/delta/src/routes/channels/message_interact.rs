//! Clicking buttons and picking in select menus on bot messages (custom fork).

use std::collections::HashSet;

use revolt_database::{events::client::EventV1, util::reference::Reference, Database, User};
use revolt_models::v0;
use revolt_permissions::ChannelPermission;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use ulid::Ulid;
use validator::Validate;

use crate::util::interactions::{
    can_see_channel, permissions_of, store_interaction, StoredInteraction,
};

/// # Use Message Component
///
/// Click a button or pick in a select menu on a bot's message.
///
/// Anyone who can see the channel may use components. Nothing is posted in
/// the channel; the bot receives a `ComponentInteract` event and may answer
/// with a private reply, a public reply or an edit of the message, within
/// 15 minutes. (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/messages/<msg>/interact", data = "<data>")]
pub async fn interact(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    msg: Reference<'_>,
    data: Json<v0::DataComponentInteract>,
) -> Result<Json<v0::CommandInvokeResponse>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    if user.bot.is_some() {
        return Err(create_error!(IsBot));
    }

    let channel = target.as_channel(db).await?;
    let permissions = permissions_of(db, &channel, &user)
        .await?
        .ok_or_else(|| create_error!(NotFound))?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;

    // 被禁言（timeout）的成员不能点：点了机器人会替他发带名字的公开回复，等于绕过禁言
    let server = channel.server().map(|s| s.to_string());
    let member = match &server {
        Some(server) => db.fetch_member(server, &user.id).await.ok(),
        None => None,
    };
    if member.as_ref().is_some_and(|m| m.in_timeout()) {
        return Err(create_error!(MissingPermission {
            permission: "SendMessage".to_string()
        }));
    }

    let message = msg.as_message_in_channel(db, channel.id()).await?;
    let unknown = || create_error!(UnknownInteraction);

    // Only bot messages have components
    if message.webhook.is_some() {
        return Err(unknown());
    }
    let bot = db.fetch_bot(&message.author).await.map_err(|_| unknown())?;
    let bot_user = db.fetch_user(&bot.id).await?;
    if !can_see_channel(db, &channel, &bot_user).await? {
        return Err(unknown());
    }

    let rows = message.components.as_deref().unwrap_or_default();
    let item = v0::find_component(rows, &data.component).ok_or_else(unknown)?;

    let (name, values) = match item {
        v0::RowItem::Button(button) => {
            if button.disabled || data.values.is_some() {
                return Err(create_error!(InvalidOperation));
            }
            (
                button
                    .label
                    .clone()
                    .filter(|l| !l.is_empty())
                    .or_else(|| button.emoji.clone())
                    .unwrap_or_default(),
                None,
            )
        }
        v0::RowItem::Select(select) => {
            if select.disabled {
                return Err(create_error!(InvalidOperation));
            }

            let values = data.values.unwrap_or_default();
            let (min, max) = select.range();
            let unique: HashSet<&str> = values.iter().map(String::as_str).collect();
            if values.len() < min
                || values.len() > max
                || unique.len() != values.len()
                || !values
                    .iter()
                    .all(|v| select.options.iter().any(|o| &o.value == v))
            {
                return Err(create_error!(FailedValidation {
                    error: "values don't match the select menu".to_string()
                }));
            }

            (
                select
                    .placeholder
                    .clone()
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| select.id.clone()),
                Some(values),
            )
        }
    };

    if !revolt_presence::is_online(&bot.id).await {
        return Err(create_error!(BotOffline));
    }

    let id = Ulid::new().to_string();
    store_interaction(
        &id,
        &StoredInteraction {
            bot: bot.id.clone(),
            user: user.id.clone(),
            channel: channel.id().to_string(),
            command: name,
            kind: v0::InteractionKind::Component,
            message: Some(message.id.clone()),
        },
    )
    .await?;

    let member = member.map(Into::into);

    EventV1::ComponentInteract(v0::ComponentInteraction {
        id: id.clone(),
        channel: channel.id().to_string(),
        server,
        message: message.id.clone(),
        component: data.component,
        values,
        user: user
            .clone()
            .into_known_static(revolt_presence::is_online(&user.id).await)
            .await,
        member,
    })
    .p(bot.id.clone())
    .await;

    Ok(Json(v0::CommandInvokeResponse { id }))
}

#[cfg(test)]
mod test {
    use crate::{
        rocket,
        util::test::{PubSubTestHelper, TestHarness},
    };
    use redis_kiss::{get_connection, AsyncCommands};
    use iso8601_timestamp::{Duration, Timestamp};
    use revolt_database::{events::client::EventV1, FieldsMember, Member, PartialMember};
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};
    use serde_json::json;

    async fn mark_online(id: &str) {
        let mut conn = get_connection().await.unwrap().into_inner();
        conn.sadd::<_, _, ()>(format!("sessions:{id}"), "test").await.unwrap();
    }

    fn components() -> serde_json::Value {
        json!([
            { "type": "row", "items": [
                { "type": "button", "id": "yes", "label": "好", "style": "success" },
                { "type": "button", "id": "off", "label": "关", "disabled": true },
                { "type": "button", "label": "文档", "style": "link", "url": "https://example.com" }
            ] },
            { "type": "row", "items": [
                { "type": "select", "id": "pick", "placeholder": "选一个", "max": 2, "options": [
                    { "label": "A", "value": "a" }, { "label": "B", "value": "b" }, { "label": "C", "value": "c" }
                ] }
            ] }
        ])
    }

    #[rocket::async_test]
    async fn buttons_selects_and_answers() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, member_session, member_user) = harness.new_user().await;
        let (_, outsider_session, _) = harness.new_user().await;
        let (server, channels) = harness.new_server(&user).await;
        let channel = &channels[0];

        let (bot, bot_user) = harness.new_bot(&user).await;
        Member::create(&harness.db, &server, &user, Some(channels.clone()))
            .await
            .unwrap();
        Member::create(&harness.db, &server, &bot_user, Some(channels.clone()))
            .await
            .unwrap();
        Member::create(&harness.db, &server, &member_user, Some(channels.clone()))
            .await
            .unwrap();

        let bot_header = || Header::new("x-bot-token", bot.token.clone());
        let user_header = |token: &str| Header::new("x-session-token", token.to_string());
        let post = |path: String, header: Header<'static>, body: serde_json::Value| {
            let client = &harness.client;
            async move {
                client
                    .post(path)
                    .header(header)
                    .header(ContentType::JSON)
                    .body(body.to_string())
                    .dispatch()
                    .await
            }
        };
        let patch = |path: String, header: Header<'static>, body: serde_json::Value| {
            let client = &harness.client;
            async move {
                client
                    .patch(path)
                    .header(header)
                    .header(ContentType::JSON)
                    .body(body.to_string())
                    .dispatch()
                    .await
            }
        };
        let messages = format!("/channels/{}/messages", channel.id());

        // Only bots may send components, and they must be valid
        let response = post(
            messages.clone(),
            user_header(&session.token),
            json!({ "content": "x", "components": components() }),
        )
        .await;
        assert_ne!(response.status(), Status::Ok);
        let response = post(
            messages.clone(),
            bot_header(),
            json!({ "content": "x", "components": [{ "type": "row", "items": [
                { "type": "button", "id": "a", "label": "a" }, { "type": "button", "id": "a", "label": "b" }
            ] }] }),
        )
        .await;
        assert_ne!(response.status(), Status::Ok);

        let response = post(
            messages.clone(),
            bot_header(),
            json!({ "content": "投票", "components": components() }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let message: v0::Message = response.into_json().await.unwrap();
        assert_eq!(message.components.as_ref().map(Vec::len), Some(2));
        let interact = format!("{messages}/{}/interact", message.id);

        // Bot offline
        let response = post(
            interact.clone(),
            user_header(&member_session.token),
            json!({ "component": "yes" }),
        )
        .await;
        assert_eq!(response.status(), Status::ServiceUnavailable);
        mark_online(&bot.id).await;

        // Wrong component, disabled, link, bad values, not in the server
        for (token, body) in [
            (&member_session.token, json!({ "component": "nope" })),
            (&member_session.token, json!({ "component": "off" })),
            (&member_session.token, json!({ "component": "文档" })),
            (&member_session.token, json!({ "component": "yes", "values": ["a"] })),
            (&member_session.token, json!({ "component": "pick", "values": [] })),
            (&member_session.token, json!({ "component": "pick", "values": ["a", "a"] })),
            (&member_session.token, json!({ "component": "pick", "values": ["a", "b", "c"] })),
            (&member_session.token, json!({ "component": "pick", "values": ["z"] })),
            (&outsider_session.token, json!({ "component": "yes" })),
        ] {
            let response = post(interact.clone(), user_header(token), body.clone()).await;
            assert_ne!(response.status(), Status::Ok, "{body}");
        }

        // Click: only the bot hears about it
        let mut bot_topic = PubSubTestHelper::new(&format!("{}!", bot.id)).await;
        let response = post(
            interact.clone(),
            user_header(&member_session.token),
            json!({ "component": "yes" }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let click: v0::CommandInvokeResponse = response.into_json().await.unwrap();
        let event = bot_topic
            .wait_for_event(|e| matches!(e, EventV1::ComponentInteract(..)))
            .await;
        let EventV1::ComponentInteract(event) = event else {
            unreachable!()
        };
        assert_eq!(event.id, click.id);
        assert_eq!(event.component, "yes");
        assert_eq!(event.message, message.id);
        assert_eq!(event.user.id, member_user.id);
        assert!(event.values.is_none());

        // Select menu
        let response = post(
            interact.clone(),
            user_header(&member_session.token),
            json!({ "component": "pick", "values": ["c", "a"] }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let event = bot_topic
            .wait_for_event(|e| matches!(e, EventV1::ComponentInteract(e) if e.component == "pick"))
            .await;
        let EventV1::ComponentInteract(event) = event else {
            unreachable!()
        };
        assert_eq!(event.values, Some(vec!["c".to_string(), "a".to_string()]));

        // Public reply says who clicked what
        let response = post(
            messages.clone(),
            bot_header(),
            json!({ "content": "收到", "interaction": click.id }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let reply: v0::Message = response.into_json().await.unwrap();
        let answered = reply.interaction.expect("interaction on reply");
        assert_eq!(answered.user, member_user.id);
        assert_eq!(answered.name, "好");
        assert!(matches!(answered.kind, v0::InteractionKind::Component));

        // History brings back the clicker so clients can show 「某某 点了」
        let response = harness
            .client
            .get(format!("{messages}?include_users=true"))
            .header(user_header(&session.token))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let history: v0::BulkMessageResponse = response.into_json().await.unwrap();
        let v0::BulkMessageResponse::MessagesAndUsers { users, members, .. } = history else {
            panic!("expected users")
        };
        assert!(users.iter().any(|u| u.id == member_user.id));
        assert!(members
            .unwrap_or_default()
            .iter()
            .any(|m| m.id.user == member_user.id));

        // Timed out members can't click (a bot reply would speak for them)
        let mut muted = harness
            .db
            .fetch_member(&server.id, &member_user.id)
            .await
            .unwrap();
        muted
            .update(
                &harness.db,
                PartialMember {
                    timeout: Some(Timestamp::now_utc() + Duration::seconds(600)),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .unwrap();
        let response = post(
            interact.clone(),
            user_header(&member_session.token),
            json!({ "component": "yes" }),
        )
        .await;
        assert_eq!(response.status(), Status::Forbidden);
        muted
            .update(&harness.db, PartialMember::default(), vec![FieldsMember::Timeout])
            .await
            .unwrap();

        // ...only with a real interaction, and only by a bot
        let response = post(
            messages.clone(),
            bot_header(),
            json!({ "content": "x", "interaction": "01UNKNOWN0000000000000000" }),
        )
        .await;
        assert_ne!(response.status(), Status::Ok);
        let response = post(
            messages.clone(),
            user_header(&member_session.token),
            json!({ "content": "x", "interaction": click.id }),
        )
        .await;
        assert_ne!(response.status(), Status::Ok);

        // Defer reaches the user who clicked
        let mut member_topic = PubSubTestHelper::new(&format!("{}!", member_user.id)).await;
        let defer = format!("/channels/{}/interactions/{}/defer", channel.id(), click.id);
        let response = post(defer.clone(), user_header(&session.token), json!({})).await;
        assert_ne!(response.status(), Status::Ok);
        let response = post(defer, bot_header(), json!({})).await;
        assert_eq!(response.status(), Status::NoContent);
        member_topic
            .wait_for_event(|e| matches!(e, EventV1::InteractionDeferred(d) if d.id == click.id))
            .await;

        // Private reply, then edit it
        let response = post(
            format!("/channels/{}/ephemeral", channel.id()),
            bot_header(),
            json!({ "interaction": click.id, "content": "处理中…" }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let eph: v0::EphemeralMessage = response.into_json().await.unwrap();
        assert!(matches!(eph.kind, Some(v0::InteractionKind::Component)));
        let edit = format!("/channels/{}/ephemeral/{}", channel.id(), eph.message.id);
        for (header, body) in [
            (user_header(&session.token), json!({ "content": "x" })),
            (bot_header(), json!({})),
        ] {
            let response = patch(edit.clone(), header, body.clone()).await;
            assert_ne!(response.status(), Status::Ok, "{body}");
        }
        let response = patch(edit.clone(), bot_header(), json!({ "content": "好了" })).await;
        assert_eq!(response.status(), Status::Ok);
        member_topic
            .wait_for_event(|e| {
                matches!(e, EventV1::EphemeralMessageUpdate(u)
                    if u.id == eph.message.id && u.content.as_deref() == Some("好了"))
            })
            .await;

        // Bot swaps components without marking the message edited, then removes them
        let path = format!("{messages}/{}", message.id);
        let response = patch(
            path.clone(),
            bot_header(),
            json!({ "components": [{ "type": "row", "items": [
                { "type": "button", "id": "yes", "label": "已结束", "disabled": true }
            ] }] }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let edited: v0::Message = response.into_json().await.unwrap();
        assert!(edited.edited.is_none());
        assert_eq!(edited.content.as_deref(), Some("投票"));
        let response = post(
            interact.clone(),
            user_header(&member_session.token),
            json!({ "component": "yes" }),
        )
        .await;
        assert_ne!(response.status(), Status::Ok);

        let response = patch(path, bot_header(), json!({ "components": [] })).await;
        assert_eq!(response.status(), Status::Ok);
        let stored = harness.db.fetch_message(&message.id).await.unwrap();
        assert!(stored.components.is_none());
    }
}
