use revolt_database::{util::reference::Reference, Database, PartialBot, User};
use revolt_models::v0;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use validator::Validate;

/// # Set Bot Commands
///
/// Replace the full list of slash commands a bot offers.
///
/// May be called by the bot itself (bot token) or by its owner.
/// An empty list removes all commands. (Custom fork.)
#[openapi(tag = "Bots")]
#[put("/<bot_id>/commands", data = "<data>")]
pub async fn set_bot_commands(
    db: &State<Database>,
    user: User,
    bot_id: Reference<'_>,
    data: Json<v0::DataSetBotCommands>,
) -> Result<Json<Vec<v0::BotCommand>>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    v0::check_bot_commands(&data.commands)
        .map_err(|error| create_error!(FailedValidation { error }))?;

    if let Some(command) = data.commands.iter().find(|c| {
        c.permissions
            .is_some_and(|bits| !crate::util::interactions::known_permission_bits(bits))
    }) {
        return Err(create_error!(FailedValidation {
            error: format!("`{}`: unknown permission bits", command.name)
        }));
    }

    let mut bot = bot_id.as_bot(db).await?;
    if bot.owner != user.id && bot.id != user.id {
        return Err(create_error!(NotFound));
    }

    bot.update(
        db,
        PartialBot {
            commands: Some(data.commands),
            ..Default::default()
        },
        vec![],
    )
    .await?;

    Ok(Json(bot.commands))
}

/// # Fetch Bot Commands
///
/// Fetch the slash commands a bot offers.
///
/// May be called by the bot itself or by its owner. (Custom fork.)
#[openapi(tag = "Bots")]
#[get("/<bot_id>/commands")]
pub async fn fetch_bot_commands(
    db: &State<Database>,
    user: User,
    bot_id: Reference<'_>,
) -> Result<Json<Vec<v0::BotCommand>>> {
    let bot = bot_id.as_bot(db).await?;
    if bot.owner != user.id && bot.id != user.id {
        return Err(create_error!(NotFound));
    }

    Ok(Json(bot.commands))
}

#[cfg(test)]
mod test {
    use crate::{rocket, util::test::TestHarness};
    use revolt_database::Bot;
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};
    use serde_json::json;

    #[rocket::async_test]
    async fn set_and_fetch_commands() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, _, stranger) = harness.new_user().await;
        let (_, stranger_session) = harness.account_from_user(stranger.id.clone()).await;

        let (bot, _) = Bot::create(&harness.db, TestHarness::rand_string(), &user, None)
            .await
            .expect("`Bot`");

        let body = json!({
            "commands": [{
                "name": "私密频道",
                "description": "开一个只有你们能看见的频道",
                "options": [
                    { "name": "成员", "description": "谁能进", "type": "user", "required": true },
                    { "name": "分钟", "description": "多久后关闭", "type": "integer",
                      "choices": [{ "name": "30 分钟", "value": 30 }, { "name": "1 小时", "value": 60 }] }
                ]
            }]
        });

        // The bot itself can set them
        let response = harness
            .client
            .put(format!("/bots/{}/commands", bot.id))
            .header(Header::new("x-bot-token", bot.token.clone()))
            .header(ContentType::JSON)
            .body(body.to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let commands: Vec<v0::BotCommand> = response.into_json().await.expect("commands");
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].options[1].choices.len(), 2);

        // The owner can read them
        let response = harness
            .client
            .get(format!("/bots/{}/commands", bot.id))
            .header(Header::new("x-session-token", session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let commands: Vec<v0::BotCommand> = response.into_json().await.expect("commands");
        assert_eq!(commands[0].name, "私密频道");

        // Someone else can't
        let response = harness
            .client
            .put(format!("/bots/{}/commands", bot.id))
            .header(Header::new("x-session-token", stranger_session.token.clone()))
            .header(ContentType::JSON)
            .body(json!({ "commands": [] }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NotFound);

        // Bad names are refused
        let response = harness
            .client
            .put(format!("/bots/{}/commands", bot.id))
            .header(Header::new("x-session-token", session.token.clone()))
            .header(ContentType::JSON)
            .body(json!({ "commands": [{ "name": "Has Space", "description": "x" }] }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest);

        // Unknown permission bits and repeated choice values are refused
        for commands in [
            json!([{ "name": "a", "description": "x", "permissions": -1 }]),
            json!([{ "name": "a", "description": "x", "permissions": 1_i64 << 45 }]),
            json!([{ "name": "a", "description": "x", "options": [
                { "name": "o", "description": "x", "type": "integer",
                  "choices": [{ "name": "one", "value": 1 }, { "name": "uno", "value": 1 }] }] }]),
        ] {
            let response = harness
                .client
                .put(format!("/bots/{}/commands", bot.id))
                .header(Header::new("x-session-token", session.token.clone()))
                .header(ContentType::JSON)
                .body(json!({ "commands": commands }).to_string())
                .dispatch()
                .await;
            assert_eq!(response.status(), Status::BadRequest, "{commands}");
        }

        // Empty list clears
        let response = harness
            .client
            .put(format!("/bots/{}/commands", bot.id))
            .header(Header::new("x-session-token", session.token.clone()))
            .header(ContentType::JSON)
            .body(json!({ "commands": [] }).to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let stored = harness.db.fetch_bot(&bot.id).await.unwrap();
        assert!(stored.commands.is_empty());
    }
}
