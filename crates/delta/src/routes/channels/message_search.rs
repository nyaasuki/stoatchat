use revolt_database::{
    util::{permissions::DatabasePermissionQuery, reference::Reference},
    Database, Message, MessageFilter, MessageQuery, MessageTimePeriod, User,
};
use revolt_models::v0;
use revolt_permissions::{calculate_channel_permissions, ChannelPermission};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use validator::Validate;

/// # Search for Messages
///
/// This route searches for messages within the given parameters.
#[openapi(tag = "Messaging")]
#[post("/<target>/search", data = "<options>")]
pub async fn search(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    options: Json<v0::DataMessageSearch>,
) -> Result<Json<v0::BulkMessageResponse>> {
    if user.bot.is_some() {
        return Err(create_error!(IsBot));
    }

    let options = options.into_inner();
    options.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    if options.query.is_some() && options.pinned.is_some() {
        return Err(create_error!(InvalidOperation));
    }

    let channel = target.as_channel(db).await?;

    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    calculate_channel_permissions(&mut query)
        .await
        .throw_if_lacking_channel_permission(ChannelPermission::ReadMessageHistory)?;

    let v0::DataMessageSearch {
        query,
        pinned,
        limit,
        before,
        after,
        sort,
        include_users,
    } = options;

    Message::fetch_with_users(
        db,
        MessageQuery {
            filter: MessageFilter {
                channel: Some(channel.id().to_string()),
                query,
                pinned,
                ..Default::default()
            },
            time_period: MessageTimePeriod::Absolute {
                before,
                after,
                sort: Some(sort),
            },
            limit,
        },
        &user,
        include_users,
        channel.server(),
    )
    .await
    .map(Json)
}

#[cfg(test)]
mod test {
    use crate::util::test::TestHarness;
    use revolt_database::Message;
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};
    use ulid::Ulid;

    async fn search(
        harness: &TestHarness,
        token: &str,
        channel: &str,
        query: &str,
    ) -> Vec<String> {
        let response = harness
            .client
            .post(format!("/channels/{channel}/search"))
            .header(Header::new("x-session-token", token.to_string()))
            .header(ContentType::JSON)
            .body(json!({ "query": query, "sort": "Relevance" }).to_string())
            .dispatch()
            .await;

        assert_eq!(response.status(), Status::Ok);
        let messages: v0::BulkMessageResponse = response.into_json().await.expect("messages");
        let v0::BulkMessageResponse::JustMessages(messages) = messages else {
            panic!("expected plain message list");
        };

        let mut contents: Vec<String> = messages
            .into_iter()
            .filter_map(|message| message.content)
            .collect();
        contents.sort();
        contents
    }

    #[rocket::async_test]
    async fn search_cjk_substrings() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (server, channels) = harness.new_server(&user).await;
        let (channel, _, _) = harness.new_message(&user, &server, channels).await;

        for content in ["今晚一起玩原神吗", "原神启动！", "明天打崩坏", "Genshin 启动"] {
            harness
                .db
                .insert_message(&Message {
                    id: Ulid::new().to_string(),
                    channel: channel.id().to_string(),
                    author: user.id.clone(),
                    content: Some(content.to_string()),
                    ..Default::default()
                })
                .await
                .expect("message inserted");
        }

        let token = session.token.as_str();
        let channel = channel.id();

        assert_eq!(
            search(&harness, token, channel, "原神").await,
            vec!["今晚一起玩原神吗", "原神启动！"]
        );
        assert_eq!(
            search(&harness, token, channel, "原神 -今晚").await,
            vec!["原神启动！"]
        );
        assert_eq!(
            search(&harness, token, channel, "genshin 启动").await,
            vec!["Genshin 启动"]
        );
        assert!(search(&harness, token, channel, "星穹").await.is_empty());

        // Queries without CJK still go through the text index
        assert_eq!(
            search(&harness, token, channel, "genshin").await,
            vec!["Genshin 启动"]
        );
    }
}
