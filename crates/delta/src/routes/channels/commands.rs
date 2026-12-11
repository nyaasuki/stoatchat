//! Slash commands in a channel (custom fork): list what can be run here,
//! and run one. Running a command posts nothing in the channel; the
//! invocation goes only to the bot.

use std::collections::HashSet;

use revolt_database::{
    events::client::EventV1, util::permissions::DatabasePermissionQuery,
    util::reference::Reference, Channel, Database, User,
};
use revolt_models::v0;
use revolt_permissions::{calculate_channel_permissions, ChannelPermission, PermissionValue};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use ulid::Ulid;
use validator::Validate;

use rocket_empty::EmptyResponse;

use crate::util::interactions::{
    can_see_channel, can_talk_in_channel, load_autocomplete, store_autocomplete, store_interaction,
    take_autocomplete, ulid_age_secs, StoredAutocomplete, StoredInteraction,
    AUTOCOMPLETE_WINDOW_SECS,
};

/// Bot users that are in this channel and can see and talk in it
/// (a bot that can't send messages couldn't answer anyway)
async fn bots_in_channel(db: &Database, channel: &Channel) -> Result<Vec<User>> {
    #[allow(deprecated)]
    let candidate_ids: Vec<String> = match channel {
        Channel::TextChannel { server, .. } => db
            .fetch_all_members(server)
            .await?
            .into_iter()
            .map(|m| m.id.user)
            .collect(),
        Channel::DirectMessage { recipients, .. } | Channel::Group { recipients, .. } => {
            recipients.clone()
        }
        Channel::SavedMessages { .. } => vec![],
    };

    if candidate_ids.is_empty() {
        return Ok(vec![]);
    }

    let mut bots = vec![];
    for user in db.fetch_users(&candidate_ids).await? {
        if user.bot.is_some() && can_talk_in_channel(db, channel, &user).await? {
            bots.push(user);
        }
    }

    Ok(bots)
}

fn may_use(command: &v0::BotCommand, permissions: &PermissionValue) -> bool {
    command
        .permissions
        .is_none_or(|bits| permissions.has(bits as u64))
}

/// Name of the first permission in `bits` that `permissions` lacks
fn missing_permission(bits: i64, permissions: &PermissionValue) -> String {
    (0..52)
        .map(|i| 1u64 << i)
        .filter(|bit| bits as u64 & bit != 0 && !permissions.has(*bit))
        .find_map(|bit| ChannelPermission::try_from(bit).ok())
        .map(|p| p.to_string())
        .unwrap_or_else(|| bits.to_string())
}

/// # List Channel Commands
///
/// Lists the slash commands the current user can run in this channel,
/// grouped by bot. Only bots that are in the channel and can see it are
/// included, and commands needing permissions the user lacks are left out.
/// (Custom fork.)
#[openapi(tag = "Bots")]
#[get("/<target>/commands")]
pub async fn list_commands(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
) -> Result<Json<Vec<v0::ChannelBotCommands>>> {
    let channel = target.as_channel(db).await?;
    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    let permissions = calculate_channel_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;

    // Running a command needs the same permission as sending a message
    if !permissions.has_channel_permission(ChannelPermission::SendMessage) {
        return Ok(Json(vec![]));
    }

    let mut result = vec![];
    for bot_user in bots_in_channel(db, &channel).await? {
        if bot_user.id == user.id {
            continue;
        }

        let Ok(bot) = db.fetch_bot(&bot_user.id).await else {
            continue;
        };

        let commands: Vec<v0::BotCommand> = bot
            .commands
            .into_iter()
            .filter(|c| may_use(c, &permissions))
            .collect();

        if !commands.is_empty() {
            result.push(v0::ChannelBotCommands {
                bot: bot.id,
                commands,
            });
        }
    }

    Ok(Json(result))
}

/// Whether a user, channel or role id given as an option value points to
/// something in this channel's place that the caller may refer to
async fn points_here(
    db: &Database,
    channel: &Channel,
    user: &User,
    option_type: v0::CommandOptionType,
    s: &str,
) -> bool {
    #[allow(deprecated)]
    match (option_type, channel) {
        (v0::CommandOptionType::User, Channel::TextChannel { server, .. }) => {
            db.fetch_member(server, s).await.is_ok()
        }
        (
            v0::CommandOptionType::User,
            Channel::DirectMessage { recipients, .. } | Channel::Group { recipients, .. },
        ) => recipients.iter().any(|r| r == s),
        // The caller must be able to see the channel they name,
        // or it could be used to probe for (or act on) hidden channels
        (v0::CommandOptionType::Channel, _) => match db.fetch_channel(s).await {
            Ok(other) => {
                let same_place = match channel.server() {
                    Some(server) => other.server() == Some(server),
                    None => other.id() == channel.id(),
                };
                same_place && can_see_channel(db, &other, user).await.unwrap_or(false)
            }
            Err(_) => false,
        },
        (v0::CommandOptionType::Role, Channel::TextChannel { server, .. }) => db
            .fetch_server(server)
            .await
            .is_ok_and(|server| server.roles.contains_key(s)),
        (v0::CommandOptionType::String, _) => true,
        _ => false,
    }
}

/// Check option values against the command's declared options
async fn validate_options(
    db: &Database,
    channel: &Channel,
    user: &User,
    command: &v0::BotCommand,
    given: Vec<v0::CommandOptionValue>,
) -> std::result::Result<Vec<v0::CommandOptionValue>, String> {
    let mut seen = HashSet::new();

    for value in &given {
        let Some(option) = command.options.iter().find(|o| o.name == value.name) else {
            return Err(format!("unknown option `{}`", value.name));
        };

        if !seen.insert(value.name.as_str()) {
            return Err(format!("option `{}` given twice", value.name));
        }

        if !option.option_type.accepts(&value.value) {
            return Err(format!("option `{}` has the wrong type", value.name));
        }

        if !option.choices.is_empty() && !option.choices.iter().any(|c| c.value == value.value) {
            return Err(format!("option `{}` must be one of its choices", value.name));
        }

        if let v0::CommandValue::String(s) = &value.value {
            if s.chars().count() > 2000 {
                return Err(format!("option `{}` is too long", value.name));
            }

            if !points_here(db, channel, user, option.option_type, s).await {
                return Err(format!("option `{}` does not point to anything here", value.name));
            }
        }
    }

    for option in &command.options {
        if option.required && !seen.contains(option.name.as_str()) {
            return Err(format!("option `{}` is required", option.name));
        }
    }

    Ok(given)
}

/// # Run Command
///
/// Runs a bot's slash command in this channel.
///
/// Nothing is posted in the channel. The bot receives a `CommandInvoke`
/// event on its own connection and may answer with a normal message, a
/// private reply (`POST /channels/{id}/ephemeral` with the returned
/// interaction id) or both. (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/commands", data = "<data>")]
pub async fn invoke_command(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataInvokeCommand>,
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
    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    let permissions = calculate_channel_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::SendMessage)?;

    // The bot must be in this channel and able to see it
    let bot = db
        .fetch_bot(&data.bot)
        .await
        .map_err(|_| create_error!(UnknownCommand))?;
    let bot_user = db.fetch_user(&bot.id).await?;
    if !can_talk_in_channel(db, &channel, &bot_user).await? {
        return Err(create_error!(UnknownCommand));
    }

    let command = bot
        .commands
        .iter()
        .find(|c| c.name == data.command)
        .ok_or_else(|| create_error!(UnknownCommand))?;

    if !may_use(command, &permissions) {
        return Err(create_error!(MissingPermission {
            permission: missing_permission(command.permissions.unwrap_or_default(), &permissions)
        }));
    }

    let options = validate_options(db, &channel, &user, command, data.options)
        .await
        .map_err(|error| create_error!(FailedValidation { error }))?;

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
            command: command.name.clone(),
            kind: v0::InteractionKind::Command,
            message: None,
        },
    )
    .await?;

    let server = channel.server().map(|s| s.to_string());
    let member = match &server {
        Some(server) => db.fetch_member(server, &user.id).await.ok().map(Into::into),
        None => None,
    };

    EventV1::CommandInvoke(v0::CommandInvocation {
        id: id.clone(),
        command: command.name.clone(),
        options,
        channel: channel.id().to_string(),
        server,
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

/// # Ask For Suggestions
///
/// While the user types an option that has `autocomplete`, ask its bot for
/// suggestions. The bot receives `CommandAutocomplete` and has 3 seconds to
/// answer; its suggestions arrive as an `AutocompleteResult` event carrying
/// the returned id. Suggestions are only hints: whatever the user finally
/// runs goes to the bot unchecked against them. (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/autocomplete", data = "<data>")]
pub async fn request_autocomplete(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataCommandAutocomplete>,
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
    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    let permissions = calculate_channel_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::SendMessage)?;

    let bot = db
        .fetch_bot(&data.bot)
        .await
        .map_err(|_| create_error!(UnknownCommand))?;
    let bot_user = db.fetch_user(&bot.id).await?;
    if !can_talk_in_channel(db, &channel, &bot_user).await? {
        return Err(create_error!(UnknownCommand));
    }

    let command = bot
        .commands
        .iter()
        .find(|c| c.name == data.command)
        .ok_or_else(|| create_error!(UnknownCommand))?;

    if !may_use(command, &permissions) {
        return Err(create_error!(MissingPermission {
            permission: missing_permission(command.permissions.unwrap_or_default(), &permissions)
        }));
    }

    let focused = command
        .options
        .iter()
        .find(|o| o.name == data.focused && o.autocomplete)
        .ok_or_else(|| create_error!(InvalidOperation))?;

    // Other options are passed along as hints. They must fit the command;
    // users, channels and roles are checked like a real run, and one that
    // doesn't point to anything the caller may name here is left out
    // (it may still be half typed), so the bot never sees a hidden channel.
    let mut seen = HashSet::new();
    let mut hints = Vec::with_capacity(data.options.len());
    for value in data.options {
        let option = command.options.iter().find(|o| o.name == value.name);
        let fits = value.name != focused.name
            && seen.insert(value.name.clone())
            && option.is_some_and(|o| o.option_type.accepts(&value.value))
            && match &value.value {
                v0::CommandValue::String(s) => s.chars().count() <= 2000,
                _ => true,
            };
        let Some(option) = option.filter(|_| fits) else {
            return Err(create_error!(FailedValidation {
                error: format!("option `{}` doesn't fit the command", value.name)
            }));
        };
        if let v0::CommandValue::String(s) = &value.value {
            if !points_here(db, &channel, &user, option.option_type, s).await {
                continue;
            }
        }
        hints.push(value);
    }

    if !revolt_presence::is_online(&bot.id).await {
        return Err(create_error!(BotOffline));
    }

    let id = Ulid::new().to_string();
    store_autocomplete(
        &id,
        &StoredAutocomplete {
            bot: bot.id.clone(),
            user: user.id.clone(),
            channel: channel.id().to_string(),
            option_type: focused.option_type,
        },
    )
    .await?;

    EventV1::CommandAutocomplete(v0::CommandAutocomplete {
        id: id.clone(),
        command: command.name.clone(),
        focused: focused.name.clone(),
        value: data.value,
        options: hints,
        channel: channel.id().to_string(),
        server: channel.server().map(|s| s.to_string()),
        user: user.id.clone(),
    })
    .p(bot.id.clone())
    .await;

    Ok(Json(v0::CommandInvokeResponse { id }))
}

/// # Answer With Suggestions
///
/// Bots only. Answer a `CommandAutocomplete` event with up to 25
/// suggestions, within 3 seconds. Each request can be answered once.
/// (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/autocomplete/<id>", data = "<data>")]
pub async fn answer_autocomplete(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    id: &str,
    data: Json<v0::DataAutocompleteChoices>,
) -> Result<EmptyResponse> {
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

    let late = ulid_age_secs(id).is_none_or(|age| age > AUTOCOMPLETE_WINDOW_SECS as f64);
    let mine = |s: &StoredAutocomplete| s.bot == user.id && s.channel == channel.id();
    let stored = load_autocomplete(id)
        .await?
        .filter(|s| mine(s) && !late)
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    // Check before using up the request, so a mistake can be corrected in time
    v0::check_choices(&data.choices, stored.option_type)
        .map_err(|error| create_error!(FailedValidation { error }))?;

    // Only the first answer gets through
    let stored = take_autocomplete(id)
        .await?
        .filter(mine)
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    EventV1::AutocompleteResult(v0::AutocompleteResult {
        id: id.to_string(),
        channel: channel.id().to_string(),
        choices: data.choices,
    })
    .p(stored.user)
    .await;

    Ok(EmptyResponse)
}

#[cfg(test)]
mod test {
    use crate::{
        rocket,
        util::test::{PubSubTestHelper, TestHarness},
    };
    use redis_kiss::{get_connection, AsyncCommands};
    use revolt_database::{events::client::EventV1, Member, PartialBot};
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};
    use serde_json::json;

    async fn mark_online(id: &str) {
        let mut conn = get_connection().await.unwrap().into_inner();
        conn.sadd::<_, _, ()>(format!("sessions:{id}"), "test").await.unwrap();
    }

    fn commands() -> Vec<v0::BotCommand> {
        serde_json::from_value(json!([
            { "name": "ping", "description": "pong" },
            { "name": "open", "description": "open a private channel",
              "options": [
                { "name": "who", "description": "member", "type": "user", "required": true },
                { "name": "minutes", "description": "how long", "type": "integer",
                  "choices": [{ "name": "half an hour", "value": 30 }] }
              ] },
            { "name": "admin", "description": "needs ManageChannel", "permissions": 1 }
        ]))
        .unwrap()
    }

    #[rocket::async_test]
    async fn list_and_invoke() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, member_session, member_user) = harness.new_user().await;
        let (server, channels) = harness.new_server(&user).await;
        let channel = &channels[0];

        let (mut bot, bot_user) = harness.new_bot(&user).await;
        bot.update(
            &harness.db,
            PartialBot {
                commands: Some(commands()),
                ..Default::default()
            },
            vec![],
        )
        .await
        .unwrap();

        Member::create(&harness.db, &server, &bot_user, Some(channels.clone()))
            .await
            .unwrap();
        Member::create(&harness.db, &server, &member_user, Some(channels.clone()))
            .await
            .unwrap();

        // Owner sees all three, a plain member doesn't see the admin command
        let response = harness
            .client
            .get(format!("/channels/{}/commands", channel.id()))
            .header(Header::new("x-session-token", session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let list: Vec<v0::ChannelBotCommands> = response.into_json().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].bot, bot.id);
        assert_eq!(list[0].commands.len(), 3);

        let response = harness
            .client
            .get(format!("/channels/{}/commands", channel.id()))
            .header(Header::new("x-session-token", member_session.token.clone()))
            .dispatch()
            .await;
        let list: Vec<v0::ChannelBotCommands> = response.into_json().await.unwrap();
        assert_eq!(list[0].commands.len(), 2);

        // Bot offline
        let invoke = |token: String, body: serde_json::Value| {
            let client = &harness.client;
            let path = format!("/channels/{}/commands", channel.id());
            async move {
                client
                    .post(path)
                    .header(Header::new("x-session-token", token))
                    .header(ContentType::JSON)
                    .body(body.to_string())
                    .dispatch()
                    .await
            }
        };

        let response = invoke(
            member_session.token.clone(),
            json!({ "bot": bot.id, "command": "ping" }),
        )
        .await;
        assert_eq!(response.status(), Status::ServiceUnavailable);

        mark_online(&bot.id).await;

        // Bad options
        for body in [
            json!({ "bot": bot.id, "command": "nope" }),
            json!({ "bot": bot.id, "command": "open" }),
            json!({ "bot": bot.id, "command": "open", "options": [{ "name": "who", "value": "nobody" }] }),
            json!({ "bot": bot.id, "command": "open", "options": [
                { "name": "who", "value": member_user.id }, { "name": "minutes", "value": 45 }] }),
            json!({ "bot": bot.id, "command": "open", "options": [{ "name": "who", "value": 3 }] }),
            json!({ "bot": bot.id, "command": "admin" }),
        ] {
            let response = invoke(member_session.token.clone(), body.clone()).await;
            assert_ne!(response.status(), Status::Ok, "{body}");
        }

        // Good one reaches the bot's private topic, nothing in the channel
        let mut bot_topic = PubSubTestHelper::new(&format!("{}!", bot.id)).await;
        let response = invoke(
            member_session.token.clone(),
            json!({ "bot": bot.id, "command": "open", "options": [
                { "name": "who", "value": member_user.id }, { "name": "minutes", "value": 30 }] }),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
        let reply: v0::CommandInvokeResponse = response.into_json().await.unwrap();

        let event = bot_topic
            .wait_for_event(|e| matches!(e, EventV1::CommandInvoke(..)))
            .await;
        let EventV1::CommandInvoke(invocation) = event else {
            unreachable!()
        };
        assert_eq!(invocation.id, reply.id);
        assert_eq!(invocation.command, "open");
        assert_eq!(invocation.user.id, member_user.id);
        assert_eq!(invocation.server.as_deref(), Some(server.id.as_str()));
        assert_eq!(invocation.options[1].value, v0::CommandValue::Integer(30));

        let stored = harness
            .db
            .fetch_messages(revolt_database::MessageQuery {
                filter: revolt_database::MessageFilter {
                    channel: Some(channel.id().to_string()),
                    ..Default::default()
                },
                limit: Some(10),
                time_period: revolt_database::MessageTimePeriod::Absolute {
                    before: None,
                    after: None,
                    sort: None,
                },
            })
            .await
            .unwrap();
        assert!(stored.is_empty(), "running a command must not post a message");

        // Bots can't run commands
        let response = harness
            .client
            .post(format!("/channels/{}/commands", channel.id()))
            .header(Header::new("x-bot-token", bot.token.clone()))
            .header(ContentType::JSON)
            .body(json!({ "bot": bot.id, "command": "ping" }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest);
    }

    async fn set_default(harness: &TestHarness, token: &str, channel: &str, deny: u64) {
        let response = harness
            .client
            .put(format!("/channels/{channel}/permissions/default"))
            .header(Header::new("x-session-token", token.to_string()))
            .header(ContentType::JSON)
            .body(json!({ "permissions": { "allow": 0, "deny": deny } }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
    }

    #[rocket::async_test]
    async fn hidden_and_read_only_channels() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, member_session, member_user) = harness.new_user().await;
        let (server, channels) = harness.new_server(&user).await;
        let channel = &channels[0];
        let hidden = harness.new_channel(&server).await;
        let server = harness.db.fetch_server(&server.id).await.unwrap();
        let read_only = harness.new_channel(&server).await;

        let (mut bot, bot_user) = harness.new_bot(&user).await;
        bot.update(
            &harness.db,
            PartialBot {
                commands: Some(
                    serde_json::from_value(json!([
                        { "name": "close", "description": "close a channel",
                          "options": [{ "name": "where", "description": "channel",
                                        "type": "channel", "required": true }] }
                    ]))
                    .unwrap(),
                ),
                ..Default::default()
            },
            vec![],
        )
        .await
        .unwrap();

        for u in [&user, &bot_user, &member_user] {
            Member::create(&harness.db, &server, u, Some(channels.clone()))
                .await
                .unwrap();
        }
        mark_online(&bot.id).await;

        // ViewChannel = 1 << 20, SendMessage = 1 << 22
        set_default(&harness, &session.token, hidden.id(), 1 << 20).await;
        set_default(&harness, &session.token, read_only.id(), 1 << 22).await;

        let list = |token: String, channel: String| {
            let client = &harness.client;
            async move {
                let response = client
                    .get(format!("/channels/{channel}/commands"))
                    .header(Header::new("x-session-token", token))
                    .dispatch()
                    .await;
                assert_eq!(response.status(), Status::Ok);
                response
                    .into_json::<Vec<v0::ChannelBotCommands>>()
                    .await
                    .unwrap()
            }
        };

        let invoke = |token: String, channel: String, body: serde_json::Value| {
            let client = &harness.client;
            async move {
                client
                    .post(format!("/channels/{channel}/commands"))
                    .header(Header::new("x-session-token", token))
                    .header(ContentType::JSON)
                    .body(body.to_string())
                    .dispatch()
                    .await
                    .status()
            }
        };

        // Normal channel: listed
        assert_eq!(list(member_session.token.clone(), channel.id().to_string()).await.len(), 1);

        // The bot can't see the hidden channel: not listed, can't be run there
        assert!(list(session.token.clone(), hidden.id().to_string()).await.is_empty());
        assert_eq!(
            invoke(
                session.token.clone(),
                hidden.id().to_string(),
                json!({ "bot": bot.id, "command": "close",
                        "options": [{ "name": "where", "value": channel.id() }] })
            )
            .await,
            Status::NotFound
        );

        // Read-only channel: nobody without SendMessage gets commands,
        // and a bot that can't answer isn't offered either
        assert!(list(member_session.token.clone(), read_only.id().to_string()).await.is_empty());
        assert!(list(session.token.clone(), read_only.id().to_string()).await.is_empty());
        assert_eq!(
            invoke(
                member_session.token.clone(),
                read_only.id().to_string(),
                json!({ "bot": bot.id, "command": "close",
                        "options": [{ "name": "where", "value": channel.id() }] })
            )
            .await,
            Status::Forbidden
        );

        // A channel option must be one the caller can see
        let close_hidden = json!({ "bot": bot.id, "command": "close",
                                   "options": [{ "name": "where", "value": hidden.id() }] });
        assert_eq!(
            invoke(member_session.token.clone(), channel.id().to_string(), close_hidden.clone()).await,
            Status::BadRequest
        );
        assert_eq!(
            invoke(session.token.clone(), channel.id().to_string(), close_hidden).await,
            Status::Ok
        );
    }
}
