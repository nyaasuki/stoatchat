//! Pop-up forms bots open in answer to a slash command or a click (custom fork).

use revolt_database::{events::client::EventV1, util::reference::Reference, Database, User};
use revolt_models::v0;
use revolt_permissions::ChannelPermission;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use ulid::Ulid;
use validator::Validate;

use crate::util::interactions::{
    can_see_channel, claim_first_answer, load_interaction, load_modal, permissions_of,
    store_interaction, store_modal, take_modal, ulid_age_secs, StoredInteraction, StoredModal,
    MODAL_WINDOW_SECS,
};

/// # Open Form
///
/// Bots only. Opens a form for the user who ran the command or clicked.
///
/// It must be the bot's first answer to the interaction (no private reply,
/// public reply or defer before it) and come within 15 seconds of it.
/// A form can't be opened from a submitted form. The user's answers arrive
/// as a `ModalSubmit` event. (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/interactions/<id>/modal", data = "<data>")]
pub async fn open_modal(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    id: &str,
    data: Json<v0::DataOpenModal>,
) -> Result<Json<v0::ModalOpenResponse>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;
    data.check()
        .map_err(|error| create_error!(FailedValidation { error }))?;

    if user.bot.is_none() {
        return Err(create_error!(IsNotBot));
    }

    let channel = target.as_channel(db).await?;
    let stored = load_interaction(id)
        .await?
        .filter(|s| s.bot == user.id && s.channel == channel.id())
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    if matches!(stored.kind, v0::InteractionKind::Modal) {
        return Err(create_error!(FailedValidation {
            error: "a submitted form can't open another form".to_string()
        }));
    }

    if ulid_age_secs(id).is_none_or(|age| age > MODAL_WINDOW_SECS as f64) {
        return Err(create_error!(FailedValidation {
            error: format!("forms must be opened within {MODAL_WINDOW_SECS} seconds")
        }));
    }

    let target_user = db
        .fetch_user(&stored.user)
        .await
        .map_err(|_| create_error!(UnknownUser))?;
    if !can_see_channel(db, &channel, &target_user).await? {
        return Err(create_error!(UnknownUser));
    }

    if !claim_first_answer(id).await? {
        return Err(create_error!(FailedValidation {
            error: "a form must be the first answer to an interaction".to_string()
        }));
    }

    let modal_id = Ulid::new().to_string();
    store_modal(
        &modal_id,
        &StoredModal {
            bot: user.id.clone(),
            user: stored.user.clone(),
            channel: channel.id().to_string(),
            interaction: id.to_string(),
            custom_id: data.id,
            title: data.title.clone(),
            fields: data.fields.clone(),
            message: stored.message,
        },
    )
    .await?;

    EventV1::ModalOpen(v0::ModalOpen {
        id: modal_id.clone(),
        interaction: id.to_string(),
        channel: channel.id().to_string(),
        bot: user.id.clone(),
        title: data.title,
        fields: data.fields,
    })
    .p(stored.user)
    .await;

    Ok(Json(v0::ModalOpenResponse { id: modal_id }))
}

/// # Submit Form
///
/// Send the answers to a form a bot opened for you. Each form can be
/// submitted once, within 15 minutes. The bot receives `ModalSubmit` with a
/// new interaction id and answers it like a command. (Custom fork.)
#[openapi(tag = "Bots")]
#[post("/<target>/modals/<id>", data = "<data>")]
pub async fn submit_modal(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    id: &str,
    data: Json<v0::DataSubmitModal>,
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

    // Same rule as clicking: a timed out member can't make the bot speak for them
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

    let mine = |s: &StoredModal| s.user == user.id && s.channel == channel.id();
    let stored = load_modal(id)
        .await?
        .filter(mine)
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    let fields = v0::check_modal_answers(&stored.fields, &data.fields)
        .map_err(|error| create_error!(FailedValidation { error }))?;

    let bot_user = db
        .fetch_user(&stored.bot)
        .await
        .map_err(|_| create_error!(UnknownInteraction))?;
    if !can_see_channel(db, &channel, &bot_user).await? {
        return Err(create_error!(UnknownInteraction));
    }

    // Keep the form if the bot is away, so the user can try again
    if !revolt_presence::is_online(&stored.bot).await {
        return Err(create_error!(BotOffline));
    }

    // Only the first submit gets through
    let stored = take_modal(id)
        .await?
        .filter(mine)
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    let interaction = Ulid::new().to_string();
    store_interaction(
        &interaction,
        &StoredInteraction {
            bot: stored.bot.clone(),
            user: user.id.clone(),
            channel: channel.id().to_string(),
            command: stored.title.clone(),
            kind: v0::InteractionKind::Modal,
            message: stored.message.clone(),
        },
    )
    .await?;

    EventV1::ModalSubmit(v0::ModalSubmission {
        id: interaction.clone(),
        modal: stored.custom_id,
        interaction: stored.interaction,
        fields,
        channel: channel.id().to_string(),
        server,
        message: stored.message,
        user: user
            .clone()
            .into_known_static(revolt_presence::is_online(&user.id).await)
            .await,
        member: member.map(Into::into),
    })
    .p(stored.bot)
    .await;

    Ok(Json(v0::CommandInvokeResponse { id: interaction }))
}

#[cfg(test)]
mod test {
    //! Forms, and autocomplete (both bot answers with their own rules)

    use std::time::{Duration, SystemTime};

    use crate::{
        rocket,
        util::{
            interactions::{store_interaction, StoredInteraction},
            test::{PubSubTestHelper, TestHarness},
        },
    };
    use redis_kiss::{get_connection, AsyncCommands};
    use revolt_database::{events::client::EventV1, Member, PartialBot};
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};
    use serde_json::json;
    use ulid::Ulid;

    async fn mark_online(id: &str) {
        let mut conn = get_connection().await.unwrap().into_inner();
        conn.sadd::<_, _, ()>(format!("sessions:{id}"), "test").await.unwrap();
    }

    fn commands() -> Vec<v0::BotCommand> {
        serde_json::from_value(json!([
            { "name": "signup", "description": "报名" },
            { "name": "find", "description": "找歌", "options": [
                { "name": "song", "description": "歌名", "type": "string", "required": true, "autocomplete": true },
                { "name": "n", "description": "几首", "type": "integer" },
                { "name": "where", "description": "频道", "type": "channel" }
            ] }
        ]))
        .unwrap()
    }

    fn form() -> serde_json::Value {
        json!({
            "id": "signup-form",
            "title": "活动报名",
            "fields": [
                { "type": "text", "id": "name", "label": "名字", "max_length": 20 },
                { "type": "text", "id": "note", "label": "备注", "style": "paragraph", "required": false },
                { "type": "select", "id": "day", "label": "哪天", "options": [
                    { "label": "周六", "value": "sat" }, { "label": "周日", "value": "sun" }
                ] }
            ]
        })
    }

    struct Setup {
        harness: TestHarness,
        owner_token: String,
        member_token: String,
        member_id: String,
        bot_id: String,
        bot_token: String,
        channel: String,
    }

    async fn setup() -> Setup {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, member_session, member_user) = harness.new_user().await;
        let (server, channels) = harness.new_server(&user).await;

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
        for u in [&user, &bot_user, &member_user] {
            Member::create(&harness.db, &server, u, Some(channels.clone()))
                .await
                .unwrap();
        }
        mark_online(&bot.id).await;

        Setup {
            owner_token: session.token,
            member_token: member_session.token,
            member_id: member_user.id,
            bot_id: bot.id,
            bot_token: bot.token,
            channel: channels[0].id().to_string(),
            harness,
        }
    }

    impl Setup {
        fn bot(&self) -> Header<'static> {
            Header::new("x-bot-token", self.bot_token.clone())
        }

        fn member(&self) -> Header<'static> {
            Header::new("x-session-token", self.member_token.clone())
        }

        fn owner(&self) -> Header<'static> {
            Header::new("x-session-token", self.owner_token.clone())
        }

        async fn post(
            &self,
            path: String,
            header: Header<'static>,
            body: serde_json::Value,
        ) -> rocket::local::asynchronous::LocalResponse<'_> {
            self.harness
                .client
                .post(path)
                .header(header)
                .header(ContentType::JSON)
                .body(body.to_string())
                .dispatch()
                .await
        }

        /// Member runs /signup; returns the interaction id
        async fn signup(&self) -> String {
            let response = self
                .post(
                    format!("/channels/{}/commands", self.channel),
                    self.member(),
                    json!({ "bot": self.bot_id, "command": "signup" }),
                )
                .await;
            assert_eq!(response.status(), Status::Ok);
            let run: v0::CommandInvokeResponse = response.into_json().await.unwrap();
            run.id
        }

        fn modal_path(&self, interaction: &str) -> String {
            format!("/channels/{}/interactions/{interaction}/modal", self.channel)
        }

        fn submit_path(&self, modal: &str) -> String {
            format!("/channels/{}/modals/{modal}", self.channel)
        }
    }

    #[rocket::async_test]
    async fn forms() {
        let s = setup().await;
        let mut member_topic = PubSubTestHelper::new(&format!("{}!", s.member_id)).await;
        let mut bot_topic = PubSubTestHelper::new(&format!("{}!", s.bot_id)).await;

        let run = s.signup().await;

        // Bad forms, and only the bot may open one
        let mut bad_select = form();
        bad_select["fields"][2]["max"] = json!(3);
        for (header, body) in [
            (s.member(), form()),
            (s.bot(), json!({ "id": "x", "title": "", "fields": form()["fields"] })),
            (s.bot(), json!({ "id": "x", "title": "x", "fields": [] })),
            (s.bot(), bad_select),
        ] {
            let response = s.post(s.modal_path(&run), header, body.clone()).await;
            assert_ne!(response.status(), Status::Ok, "{body}");
        }

        // Opens for the member who ran the command
        let response = s.post(s.modal_path(&run), s.bot(), form()).await;
        assert_eq!(response.status(), Status::Ok);
        let opened: v0::ModalOpenResponse = response.into_json().await.unwrap();
        let event = member_topic
            .wait_for_event(|e| matches!(e, EventV1::ModalOpen(..)))
            .await;
        let EventV1::ModalOpen(event) = event else {
            unreachable!()
        };
        assert_eq!(event.id, opened.id);
        assert_eq!(event.interaction, run);
        assert_eq!(event.bot, s.bot_id);
        assert_eq!(event.title, "活动报名");
        assert_eq!(event.fields.len(), 3);

        // Only once per interaction
        let response = s.post(s.modal_path(&run), s.bot(), form()).await;
        assert_eq!(response.status(), Status::BadRequest);

        // Not after another answer
        let other = s.signup().await;
        let response = s
            .post(
                format!("/channels/{}/interactions/{other}/defer", s.channel),
                s.bot(),
                json!({}),
            )
            .await;
        assert_eq!(response.status(), Status::NoContent);
        let response = s.post(s.modal_path(&other), s.bot(), form()).await;
        assert_eq!(response.status(), Status::BadRequest);

        let other = s.signup().await;
        let response = s
            .post(
                format!("/channels/{}/ephemeral", s.channel),
                s.bot(),
                json!({ "interaction": other, "content": "稍等" }),
            )
            .await;
        assert_eq!(response.status(), Status::Ok);
        let response = s.post(s.modal_path(&other), s.bot(), form()).await;
        assert_eq!(response.status(), Status::BadRequest);

        // Not 15 seconds later
        let old = Ulid::from_datetime(SystemTime::now() - Duration::from_secs(20)).to_string();
        store_interaction(
            &old,
            &StoredInteraction {
                bot: s.bot_id.clone(),
                user: s.member_id.clone(),
                channel: s.channel.clone(),
                command: "signup".into(),
                kind: v0::InteractionKind::Command,
                message: None,
            },
        )
        .await
        .unwrap();
        let response = s.post(s.modal_path(&old), s.bot(), form()).await;
        assert_eq!(response.status(), Status::BadRequest);

        // Submitting: only the member it was opened for, with fitting answers
        let good = json!({ "fields": [
            { "id": "name", "value": "岛风" },
            { "id": "day", "values": ["sun"] }
        ] });
        let response = s.post(s.submit_path(&opened.id), s.owner(), good.clone()).await;
        assert_eq!(response.status(), Status::NotFound);
        for body in [
            json!({ "fields": [{ "id": "day", "values": ["sun"] }] }),
            json!({ "fields": [{ "id": "name", "value": "x".repeat(21) }, { "id": "day", "values": ["sun"] }] }),
            json!({ "fields": [{ "id": "name", "value": "a" }, { "id": "day", "values": ["mon"] }] }),
            json!({ "fields": [{ "id": "name", "value": "a" }, { "id": "day", "values": [] }] }),
            json!({ "fields": [{ "id": "name", "values": ["a"] }, { "id": "day", "values": ["sun"] }] }),
        ] {
            let response = s.post(s.submit_path(&opened.id), s.member(), body.clone()).await;
            assert_eq!(response.status(), Status::BadRequest, "{body}");
        }

        let response = s.post(s.submit_path(&opened.id), s.member(), good.clone()).await;
        assert_eq!(response.status(), Status::Ok);
        let submitted: v0::CommandInvokeResponse = response.into_json().await.unwrap();
        let event = bot_topic
            .wait_for_event(|e| matches!(e, EventV1::ModalSubmit(..)))
            .await;
        let EventV1::ModalSubmit(event) = event else {
            unreachable!()
        };
        assert_eq!(event.id, submitted.id);
        assert_eq!(event.modal, "signup-form");
        assert_eq!(event.interaction, run);
        assert_eq!(event.user.id, s.member_id);
        assert_eq!(
            event
                .fields
                .iter()
                .map(|f| (f.id.as_str(), f.value.clone(), f.values.clone()))
                .collect::<Vec<_>>(),
            vec![
                ("name", Some("岛风".to_string()), None),
                ("note", Some(String::new()), None),
                ("day", None, Some(vec!["sun".to_string()])),
            ]
        );

        // Once only
        let response = s.post(s.submit_path(&opened.id), s.member(), good).await;
        assert_eq!(response.status(), Status::NotFound);

        // The submission is a new interaction the bot answers as usual,
        // shown as the form's title; it can't open another form
        let response = s
            .post(
                format!("/channels/{}/ephemeral", s.channel),
                s.bot(),
                json!({ "interaction": submitted.id, "content": "报名成功" }),
            )
            .await;
        assert_eq!(response.status(), Status::Ok);
        let eph: v0::EphemeralMessage = response.into_json().await.unwrap();
        assert!(matches!(eph.kind, Some(v0::InteractionKind::Modal)));
        assert_eq!(eph.command.as_deref(), Some("活动报名"));

        let response = s
            .post(
                format!("/channels/{}/messages", s.channel),
                s.bot(),
                json!({ "content": "新人报名", "interaction": submitted.id }),
            )
            .await;
        assert_eq!(response.status(), Status::Ok);
        let reply: v0::Message = response.into_json().await.unwrap();
        let answered = reply.interaction.unwrap();
        assert!(matches!(answered.kind, v0::InteractionKind::Modal));
        assert_eq!(answered.user, s.member_id);

        let response = s.post(s.modal_path(&submitted.id), s.bot(), form()).await;
        assert_eq!(response.status(), Status::BadRequest);
    }

    #[rocket::async_test]
    async fn autocomplete() {
        let s = setup().await;
        let mut member_topic = PubSubTestHelper::new(&format!("{}!", s.member_id)).await;
        let mut bot_topic = PubSubTestHelper::new(&format!("{}!", s.bot_id)).await;
        let ask = format!("/channels/{}/autocomplete", s.channel);

        // Registering: autocomplete can't go with choices, nor on other types
        for options in [
            json!([{ "name": "x", "description": "x", "type": "string", "autocomplete": true,
                     "choices": [{ "name": "a", "value": "a" }] }]),
            json!([{ "name": "x", "description": "x", "type": "user", "autocomplete": true }]),
        ] {
            let response = s
                .harness
                .client
                .put(format!("/bots/{}/commands", s.bot_id))
                .header(s.bot())
                .header(ContentType::JSON)
                .body(json!({ "commands": [{ "name": "x", "description": "x", "options": options }] }).to_string())
                .dispatch()
                .await;
            assert_eq!(response.status(), Status::BadRequest, "{options}");
        }

        // Only options marked for it, with fitting other options
        for body in [
            json!({ "bot": s.bot_id, "command": "find", "focused": "n", "value": "1" }),
            json!({ "bot": s.bot_id, "command": "nope", "focused": "song", "value": "a" }),
            json!({ "bot": s.bot_id, "command": "find", "focused": "song", "value": "a",
                    "options": [{ "name": "n", "value": "three" }] }),
            json!({ "bot": s.bot_id, "command": "find", "focused": "song", "value": "a",
                    "options": [{ "name": "song", "value": "b" }] }),
        ] {
            let response = s.post(ask.clone(), s.member(), body.clone()).await;
            assert_ne!(response.status(), Status::Ok, "{body}");
        }
        let response = s
            .post(
                ask.clone(),
                s.bot(),
                json!({ "bot": s.bot_id, "command": "find", "focused": "song" }),
            )
            .await;
        assert_ne!(response.status(), Status::Ok, "bots don't ask");

        let response = s
            .post(
                ask.clone(),
                s.member(),
                json!({ "bot": s.bot_id, "command": "find", "focused": "song", "value": "晴",
                        "options": [{ "name": "n", "value": 3 }] }),
            )
            .await;
        assert_eq!(response.status(), Status::Ok);
        let asked: v0::CommandInvokeResponse = response.into_json().await.unwrap();
        let event = bot_topic
            .wait_for_event(|e| matches!(e, EventV1::CommandAutocomplete(..)))
            .await;
        let EventV1::CommandAutocomplete(event) = event else {
            unreachable!()
        };
        assert_eq!(event.id, asked.id);
        assert_eq!(event.focused, "song");
        assert_eq!(event.value, "晴");
        assert_eq!(event.user, s.member_id);
        assert_eq!(event.options.len(), 1);

        // A channel hint is checked like a real run: one the caller can't
        // name here is left out, a real one is passed on
        for (hint, kept) in [("01HZZZZZZZZZZZZZZZZZZZZZZZ", 1), (s.channel.as_str(), 2)] {
            let response = s
                .post(
                    ask.clone(),
                    s.member(),
                    json!({ "bot": s.bot_id, "command": "find", "focused": "song", "value": "晴",
                            "options": [{ "name": "n", "value": 3 }, { "name": "where", "value": hint }] }),
                )
                .await;
            assert_eq!(response.status(), Status::Ok);
            let event = bot_topic
                .wait_for_event(|e| matches!(e, EventV1::CommandAutocomplete(..)))
                .await;
            let EventV1::CommandAutocomplete(event) = event else {
                unreachable!()
            };
            assert_eq!(event.options.len(), kept, "{hint}");
            assert!(event.options.iter().all(|o| o.name != "where" || hint == s.channel));
        }

        let answer = format!("/channels/{}/autocomplete/{}", s.channel, asked.id);

        // A wrong answer doesn't use the request up
        let response = s
            .post(answer.clone(), s.bot(), json!({ "choices": [{ "name": "一", "value": 1 }] }))
            .await;
        assert_eq!(response.status(), Status::BadRequest);
        let response = s
            .post(answer.clone(), s.member(), json!({ "choices": [] }))
            .await;
        assert_ne!(response.status(), Status::NoContent);

        let choices = json!({ "choices": [
            { "name": "晴天", "value": "qingtian" }, { "name": "晴天娃娃", "value": "wawa" }
        ] });
        let response = s.post(answer.clone(), s.bot(), choices.clone()).await;
        assert_eq!(response.status(), Status::NoContent);
        let event = member_topic
            .wait_for_event(|e| matches!(e, EventV1::AutocompleteResult(..)))
            .await;
        let EventV1::AutocompleteResult(event) = event else {
            unreachable!()
        };
        assert_eq!(event.id, asked.id);
        assert_eq!(event.channel, s.channel);
        assert_eq!(event.choices.len(), 2);

        // Once only
        let response = s.post(answer, s.bot(), choices.clone()).await;
        assert_eq!(response.status(), Status::NotFound);

        // Too late after 3 seconds
        let response = s
            .post(
                ask,
                s.member(),
                json!({ "bot": s.bot_id, "command": "find", "focused": "song", "value": "" }),
            )
            .await;
        assert_eq!(response.status(), Status::Ok);
        let asked: v0::CommandInvokeResponse = response.into_json().await.unwrap();
        tokio::time::sleep(Duration::from_millis(3300)).await;
        let response = s
            .post(
                format!("/channels/{}/autocomplete/{}", s.channel, asked.id),
                s.bot(),
                choices,
            )
            .await;
        assert_eq!(response.status(), Status::NotFound);
    }
}
