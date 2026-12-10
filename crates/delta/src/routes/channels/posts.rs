//! Custom fork: forum posts.
//!
//! A post is a text channel with a `post` field. It is not in the server's
//! channel list, uses its forum's permissions, and everything that happens in
//! it is published on the forum's event topic.

use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use revolt_database::{
    util::{
        idempotency::IdempotencyKey, permissions::DatabasePermissionQuery, reference::Reference,
    },
    Channel, Database, Message, PartialChannel, PostQuery, User, AMQP,
};
use revolt_models::v0;
use revolt_permissions::{calculate_channel_permissions, ChannelPermission, PermissionQuery};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use ulid::Ulid;
use validator::Validate;

use crate::util::forum::{forum_settings, post_info, validate_post_tags};

fn failed(error: validator::ValidationErrors) -> revolt_result::Error {
    create_error!(FailedValidation {
        error: error.to_string()
    })
}

/// # List Forum Posts
///
/// Fetch a page of posts in a forum, with their first messages and authors.
#[openapi(tag = "Forums")]
#[get("/<target>/posts?<options..>")]
pub async fn list_posts(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    options: v0::OptionsQueryPosts,
) -> Result<Json<v0::ForumPosts>> {
    let forum = target.as_channel(db).await?;
    let settings = forum_settings(&forum).ok_or_else(|| create_error!(InvalidOperation))?;

    let mut query = DatabasePermissionQuery::new(db, &user).channel(&forum);
    calculate_channel_permissions(&mut query)
        .await
        .throw_if_lacking_channel_permission(ChannelPermission::ReadMessageHistory)?;

    let sort_created = match options.sort.as_deref() {
        Some("created") => true,
        Some("activity") => false,
        None => settings.sort_by_created,
        Some(_) => {
            return Err(create_error!(FailedValidation {
                error: "sort must be `activity` or `created`".to_string()
            }))
        }
    };

    let hidden_before = settings.auto_hide.map(|minutes| {
        Ulid::from_datetime(SystemTime::now() - Duration::from_secs(minutes * 60)).to_string()
    });

    let first_page = options.before.is_none();
    let listing_hidden = options.hidden.unwrap_or_default();
    let limit = options.limit.unwrap_or(25).clamp(1, 50);
    let filtered = options.tag.is_some() || options.query.is_some();

    let posts = db
        .fetch_posts(&PostQuery {
            forum: forum.id().to_string(),
            sort_created,
            tag: options.tag.clone(),
            title: options
                .query
                .as_ref()
                .map(|text| text.trim().chars().take(100).collect::<String>())
                .filter(|text| !text.is_empty()),
            before: options.before.clone(),
            limit,
            hidden_before: hidden_before.clone(),
            hidden: listing_hidden && hidden_before.is_some(),
        })
        .await?;

    // Pinned posts sit on top of the first page of the normal list only
    let pinned = if first_page && !listing_hidden && !filtered {
        db.fetch_pinned_posts(forum.id()).await?
    } else {
        vec![]
    };

    let hidden = match &hidden_before {
        Some(threshold) if first_page && !listing_hidden => {
            db.count_hidden_posts(forum.id(), threshold).await?
        }
        _ => 0,
    };

    let cursor = if posts.len() as i64 == limit {
        posts.last().and_then(|post| match post {
            Channel::TextChannel {
                id,
                last_message_id,
                ..
            } => {
                if sort_created {
                    Some(id.clone())
                } else {
                    last_message_id.clone()
                }
            }
            _ => None,
        })
    } else {
        None
    };

    let first_ids: Vec<String> = pinned
        .iter()
        .chain(posts.iter())
        .filter_map(|post| post_info(post).and_then(|info| info.first_message.clone()))
        .collect();
    let messages = if first_ids.is_empty() {
        vec![]
    } else {
        db.fetch_messages_by_id(&first_ids).await?
    };

    let user_ids: Vec<String> = pinned
        .iter()
        .chain(posts.iter())
        .filter_map(|post| post_info(post).map(|info| info.author.clone()))
        .chain(messages.iter().map(|message| message.author.clone()))
        .collect::<HashSet<String>>()
        .into_iter()
        .collect();

    let post_ids: Vec<String> = pinned
        .iter()
        .chain(posts.iter())
        .map(|post| post.id().to_string())
        .collect();
    let replies = if post_ids.is_empty() {
        Default::default()
    } else {
        db.count_post_messages(&post_ids)
            .await?
            .into_iter()
            .map(|(id, n)| (id, n.saturating_sub(1)))
            .collect()
    };

    let users = User::fetch_many_ids_as_mutuals(db, &user, &user_ids).await?;
    let members = match forum.server() {
        Some(server) => db
            .fetch_members(server, &user_ids)
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
        None => vec![],
    };

    Ok(Json(v0::ForumPosts {
        pinned: pinned.into_iter().map(Into::into).collect(),
        posts: posts.into_iter().map(Into::into).collect(),
        messages: messages
            .into_iter()
            .map(|message| message.into_model(None, None))
            .collect(),
        users,
        members,
        cursor,
        hidden,
        replies,
    }))
}

/// # Create Forum Post
///
/// Start a new post in a forum. The body (`content`, `attachments` or both)
/// comes with it and becomes the post's first message; a post without a body
/// is refused, so there are never empty posts nobody can see.
#[openapi(tag = "Forums")]
#[post("/<target>/posts", data = "<data>")]
pub async fn create_post(
    db: &State<Database>,
    amqp: &State<AMQP>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataCreatePost>,
    idempotency: IdempotencyKey,
) -> Result<Json<v0::Channel>> {
    let data = data.into_inner();
    data.validate().map_err(failed)?;

    let has_text = data.content.as_ref().is_some_and(|c| !c.trim().is_empty());
    let has_files = data.attachments.as_ref().is_some_and(|a| !a.is_empty());
    if !has_text && !has_files {
        return Err(create_error!(EmptyMessage));
    }

    let forum = target.as_channel(db).await?;
    let settings = forum_settings(&forum).ok_or_else(|| create_error!(InvalidOperation))?;

    let mut query = DatabasePermissionQuery::new(db, &user).channel(&forum);
    let permissions = calculate_channel_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::SendMessage)?;
    let moderator = permissions.has_channel_permission(ChannelPermission::ManageMessages);

    let title = data.title.trim().to_string();
    if title.is_empty() {
        return Err(create_error!(FailedValidation {
            error: "title is empty".to_string()
        }));
    }
    validate_post_tags(settings, &data.tags, &[], moderator)?;
    if has_files {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::UploadFiles)?;
    }

    // Same rule as sending a message: new accounts can't mention in public servers
    let allow_mentions = match query.server_ref() {
        Some(server) if server.discoverable => Ulid::from_string(&user.id)
            .map(|id| id.datetime().elapsed().unwrap_or_default() >= Duration::from_secs(12 * 3600))
            .unwrap_or(true),
        _ => true,
    };
    let generate_embeds = permissions.has_channel_permission(ChannelPermission::SendEmbeds);

    let author: v0::User = user.clone().into(db, Some(&user)).await;
    query.are_we_a_member().await;
    let model_user = user
        .clone()
        .into_known_static(revolt_presence::is_online(&user.id).await)
        .await;
    let model_member: Option<v0::Member> = query
        .member_ref()
        .as_ref()
        .map(|member| member.clone().into_owned().into());

    let post = Channel::create_post(db, &forum, &user.id, title, data.tags).await?;
    let body = v0::DataMessageSend {
        nonce: None,
        content: data.content.filter(|_| has_text),
        attachments: data.attachments.filter(|_| has_files),
        replies: None,
        embeds: None,
        masquerade: None,
        interactions: None,
        components: None,
        interaction: None,
        flags: None,
    };
    if let Err(error) = Message::create_from_api(
        db,
        Some(amqp),
        post.clone(),
        body,
        v0::MessageAuthor::User(&author),
        Some(model_user),
        model_member,
        user.limits().await,
        idempotency,
        generate_embeds,
        allow_mentions,
    )
    .await
    {
        // The body didn't go through (too long, bad attachment…): don't leave an empty post behind
        post.delete(db).await.ok();
        return Err(error);
    }

    // Read it back so first_message is filled in
    let post = db.fetch_channel(post.id()).await?;
    Ok(Json(post.into()))
}

/// # Edit Forum Post
///
/// Change a post's title, tags or answer (its author or moderators), or pin
/// or close it (members who can manage messages).
#[openapi(tag = "Forums")]
#[patch("/<target>/post", data = "<data>")]
pub async fn edit_post(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataEditPost>,
) -> Result<Json<v0::Channel>> {
    let data = data.into_inner();
    data.validate().map_err(failed)?;

    let mut channel = target.as_channel(db).await?;
    let before = post_info(&channel)
        .cloned()
        .ok_or_else(|| create_error!(InvalidOperation))?;

    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    let permissions = calculate_channel_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ViewChannel)?;
    let moderator = permissions.has_channel_permission(ChannelPermission::ManageMessages);
    let author = before.author == user.id;

    let need_moderator = || -> Result<()> {
        if moderator {
            Ok(())
        } else {
            Err(create_error!(MissingPermission {
                permission: "ManageMessages".to_string()
            }))
        }
    };

    let mut post = before.clone();
    let mut name = None;

    if data.title.is_some() || data.tags.is_some() || data.answer.is_some() || data.remove_answer {
        if !author {
            need_moderator()?;
        } else if !moderator {
            // An author who can no longer post here (timed out, read-only
            // forum) can't change the post either
            permissions.throw_if_lacking_channel_permission(ChannelPermission::SendMessage)?;
        }
    }

    if let Some(title) = data.title {
        let title = title.trim().to_string();
        if title.is_empty() {
            return Err(create_error!(FailedValidation {
                error: "title is empty".to_string()
            }));
        }
        name = Some(title.chars().take(32).collect::<String>());
        post.title = title;
    }

    if let Some(tags) = data.tags {
        let forum = db.fetch_channel(&before.forum).await?;
        let settings = forum_settings(&forum).ok_or_else(|| create_error!(InvalidOperation))?;
        validate_post_tags(settings, &tags, &before.tags, moderator)?;
        post.tags = tags;
    }

    if let Some(pinned) = data.pinned {
        need_moderator()?;
        post.pinned = pinned;
    }

    if let Some(closed) = data.closed {
        need_moderator()?;
        post.closed = closed;
    }

    if data.remove_answer {
        post.answer = None;
    } else if let Some(answer) = data.answer {
        let message = db.fetch_message(&answer).await?;
        if message.channel != channel.id() || message.system.is_some() {
            return Err(create_error!(InvalidOperation));
        }
        post.answer = Some(answer);
    }

    if post == before {
        return Ok(Json(channel.into()));
    }

    channel
        .update(
            db,
            PartialChannel {
                post: Some(post),
                name,
                ..Default::default()
            },
            vec![],
        )
        .await?;

    Ok(Json(channel.into()))
}

#[cfg(test)]
mod test {
    use std::time::{Duration, SystemTime};

    use crate::{
        rocket,
        util::test::{PubSubTestHelper, TestHarness},
    };
    use revolt_database::{events::client::EventV1, Channel, Member};
    use revolt_models::v0;
    use revolt_permissions::ChannelPermission;
    use rocket::http::{ContentType, Header, Status};
    use serde_json::{json, Value};
    use ulid::Ulid;

    async fn call(
        harness: &TestHarness,
        method: &str,
        url: String,
        token: &str,
        body: Option<Value>,
    ) -> (Status, Value) {
        let request = match method {
            "GET" => harness.client.get(url),
            "POST" => harness.client.post(url),
            "PATCH" => harness.client.patch(url),
            "PUT" => harness.client.put(url),
            "DELETE" => harness.client.delete(url),
            _ => unreachable!(),
        }
        .header(ContentType::JSON)
        .header(Header::new("X-Session-Token", token.to_string()));
        let request = match body {
            Some(body) => request.body(body.to_string()),
            None => request,
        };
        let response = request.dispatch().await;
        let status = response.status();
        let json = response.into_json::<Value>().await.unwrap_or(Value::Null);
        (status, json)
    }

    fn id(value: &Value) -> String {
        value["_id"].as_str().expect("_id").to_string()
    }

    /// Custom fork: forums, posts, post events on the forum topic, listing
    /// with auto-hide, moderation, answers and cascade delete
    #[rocket::async_test]
    async fn forum_posts_lifecycle() {
        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (_, member_session, member) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;
        Member::create(&harness.db, &server, &owner, None)
            .await
            .expect("owner member");
        Member::create(&harness.db, &server, &member, None)
            .await
            .expect("member");
        let owner_token = owner_session.token.as_str();
        let member_token = member_session.token.as_str();

        // A forum is a text channel with forum settings
        let (status, forum) = call(
            &harness,
            "POST",
            format!("/servers/{}/channels", server.id),
            owner_token,
            Some(json!({
                "name": "论坛",
                "forum": {
                    "tags": [
                        { "id": "q", "name": "提问" },
                        { "id": "done", "name": "已解决", "moderated": true }
                    ],
                    "auto_hide": 60
                }
            })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(forum["forum"]["auto_hide"], json!(60));
        let forum_id = id(&forum);

        // Bad settings are refused
        let (status, _) = call(
            &harness,
            "PATCH",
            format!("/channels/{forum_id}"),
            owner_token,
            Some(json!({ "forum": { "auto_hide": 5 } })),
        )
        .await;
        assert_eq!(status, Status::BadRequest);

        // Nobody posts messages straight into the forum
        let (status, _) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/messages"),
            member_token,
            Some(json!({ "content": "hi" })),
        )
        .await;
        assert_eq!(status, Status::BadRequest);

        // Members can't put a moderated tag on their post
        let (status, _) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "好了", "tags": ["done"], "content": "好了" })),
        )
        .await;
        assert_eq!(status, Status::Forbidden);

        // A post needs a body: without one nothing is created
        for body in [
            json!({ "title": "空帖子" }),
            json!({ "title": "空帖子", "content": "  \n " }),
        ] {
            let (status, refused) = call(
                &harness,
                "POST",
                format!("/channels/{forum_id}/posts"),
                member_token,
                Some(body),
            )
            .await;
            assert_eq!(status, Status::UnprocessableEntity);
            assert_eq!(refused["type"], json!("EmptyMessage"));
        }
        assert!(
            harness
                .db
                .fetch_all_posts(&forum_id)
                .await
                .expect("posts")
                .is_empty()
        );

        // The body comes with the post and becomes its first message
        let (status, post) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "  怎么开房？  ", "tags": ["q"], "content": "在哪里开房？" })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(post["post"]["title"], json!("怎么开房？"));
        assert_eq!(post["post"]["forum"], json!(forum_id));
        let post_id = id(&post);
        let first_id = post["post"]["first_message"]
            .as_str()
            .expect("first_message")
            .to_string();
        let first = harness
            .db
            .fetch_message(&first_id)
            .await
            .expect("first message");
        assert_eq!(first.channel, post_id);
        assert_eq!(first.content.as_deref(), Some("在哪里开房？"));

        // Posts are not in the server's channel list
        let stored_server = harness.db.fetch_server(&server.id).await.expect("server");
        assert!(stored_server.channels.contains(&forum_id));
        assert!(!stored_server.channels.contains(&post_id));

        // The first message is stored as the post body
        let stored = harness.db.fetch_channel(&post_id).await.expect("post");
        let Channel::TextChannel {
            post: Some(info), ..
        } = &stored
        else {
            panic!("not a post")
        };
        assert_eq!(info.first_message.as_deref(), Some(first_id.as_str()));

        // A reply (counted in the list, not the body), published on the forum's topic
        let mut forum_events = PubSubTestHelper::new(&forum_id).await;
        let (status, reply) = call(
            &harness,
            "POST",
            format!("/channels/{post_id}/messages"),
            member_token,
            Some(json!({ "content": "服务姬 /开房" })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        let reply_for_event = id(&reply);
        forum_events
            .wait_for_event(|event| {
                matches!(event, EventV1::Message(v0::Message { id, .. }) if id == &reply_for_event)
            })
            .await;

        // A second post that has been quiet for two hours
        let (_, old) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "旧帖子", "tags": ["q"], "content": "很久以前" })),
        )
        .await;
        let old_id = id(&old);
        let long_ago =
            Ulid::from_datetime(SystemTime::now() - Duration::from_secs(2 * 3600)).to_string();
        harness
            .db
            .update_last_messsage_id(&old_id, Some(&long_ago))
            .await
            .unwrap();
        harness
            .db
            .update_last_messsage_id(&post_id, Some(&first_id))
            .await
            .unwrap();

        let (status, list) = call(
            &harness,
            "GET",
            format!("/channels/{forum_id}/posts"),
            member_token,
            None,
        )
        .await;
        assert_eq!(status, Status::Ok);
        let listed: Vec<String> = list["posts"].as_array().unwrap().iter().map(id).collect();
        assert_eq!(listed, vec![post_id.clone()]);
        assert_eq!(list["hidden"], json!(1));
        assert_eq!(list["messages"][0]["_id"], json!(first_id));
        assert_eq!(list["replies"][&post_id], json!(1));

        let (_, hidden) = call(
            &harness,
            "GET",
            format!("/channels/{forum_id}/posts?hidden=true"),
            member_token,
            None,
        )
        .await;
        let listed: Vec<String> = hidden["posts"].as_array().unwrap().iter().map(id).collect();
        assert_eq!(listed, vec![old_id.clone()]);

        let (_, searched) = call(
            &harness,
            "GET",
            format!("/channels/{forum_id}/posts?query=%E5%BC%80%E6%88%BF"),
            member_token,
            None,
        )
        .await;
        assert_eq!(searched["posts"].as_array().unwrap().len(), 1);

        // The author edits the title; only moderators pin and close
        let (status, edited) = call(
            &harness,
            "PATCH",
            format!("/channels/{post_id}/post"),
            member_token,
            Some(json!({ "title": "怎么用 /开房" })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(edited["post"]["title"], json!("怎么用 /开房"));

        let (status, _) = call(
            &harness,
            "PATCH",
            format!("/channels/{post_id}/post"),
            member_token,
            Some(json!({ "pinned": true })),
        )
        .await;
        assert_eq!(status, Status::Forbidden);

        let (status, _) = call(
            &harness,
            "PATCH",
            format!("/channels/{post_id}/post"),
            owner_token,
            Some(json!({ "pinned": true, "closed": true })),
        )
        .await;
        assert_eq!(status, Status::Ok);

        let (_, list) = call(
            &harness,
            "GET",
            format!("/channels/{forum_id}/posts"),
            member_token,
            None,
        )
        .await;
        assert_eq!(id(&list["pinned"][0]), post_id);
        assert!(list["posts"].as_array().unwrap().is_empty());

        // Closed: the member can't reply any more, moderators still can
        let (status, _) = call(
            &harness,
            "POST",
            format!("/channels/{post_id}/messages"),
            member_token,
            Some(json!({ "content": "还在吗" })),
        )
        .await;
        assert_eq!(status, Status::Forbidden);

        let (status, reply) = call(
            &harness,
            "POST",
            format!("/channels/{post_id}/messages"),
            owner_token,
            Some(json!({ "content": "在聊天框输入 /开房" })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        let reply_id = id(&reply);

        // The author marks the answer; deleting that message clears it
        let (status, answered) = call(
            &harness,
            "PATCH",
            format!("/channels/{post_id}/post"),
            member_token,
            Some(json!({ "answer": reply_id })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        assert_eq!(answered["post"]["answer"], json!(reply_id));

        // A message from another channel can't be the answer
        let (status, _) = call(
            &harness,
            "PATCH",
            format!("/channels/{old_id}/post"),
            member_token,
            Some(json!({ "answer": reply_id })),
        )
        .await;
        assert_eq!(status, Status::BadRequest);

        let (status, _) = call(
            &harness,
            "DELETE",
            format!("/channels/{post_id}/messages/{reply_id}"),
            owner_token,
            None,
        )
        .await;
        assert_eq!(status, Status::NoContent);
        let stored = harness.db.fetch_channel(&post_id).await.expect("post");
        assert!(matches!(
            stored,
            Channel::TextChannel { post: Some(ref info), .. } if info.answer.is_none()
        ));

        // A post has no permissions of its own
        let (status, _) = call(
            &harness,
            "PUT",
            format!("/channels/{post_id}/permissions/default"),
            owner_token,
            Some(json!({ "permissions": { "allow": 0, "deny": 0 } })),
        )
        .await;
        assert_eq!(status, Status::BadRequest);

        // Hiding the forum hides its posts
        let (status, _) = call(
            &harness,
            "PUT",
            format!("/channels/{forum_id}/permissions/default"),
            owner_token,
            Some(json!({ "permissions": { "allow": 0, "deny": ChannelPermission::ViewChannel as u64 } })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        let (status, _) = call(
            &harness,
            "GET",
            format!("/channels/{post_id}"),
            member_token,
            None,
        )
        .await;
        assert_ne!(status, Status::Ok);
        let (status, _) = call(
            &harness,
            "GET",
            format!("/channels/{post_id}/messages"),
            member_token,
            None,
        )
        .await;
        assert_ne!(status, Status::Ok);

        // Deleting the forum deletes its posts
        let (status, _) = call(
            &harness,
            "DELETE",
            format!("/channels/{forum_id}"),
            owner_token,
            None,
        )
        .await;
        assert_eq!(status, Status::NoContent);
        assert!(harness.db.fetch_channel(&post_id).await.is_err());
        assert!(harness.db.fetch_channel(&old_id).await.is_err());
    }

    /// Custom fork: authors may delete their own post, others need ManageMessages
    #[rocket::async_test]
    async fn forum_post_delete_rights() {
        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (_, author_session, author) = harness.new_user().await;
        let (_, other_session, other) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;
        for user in [&owner, &author, &other] {
            Member::create(&harness.db, &server, user, None)
                .await
                .expect("member");
        }

        let (_, forum) = call(
            &harness,
            "POST",
            format!("/servers/{}/channels", server.id),
            owner_session.token.as_str(),
            Some(json!({ "name": "论坛", "forum": {} })),
        )
        .await;
        let forum_id = id(&forum);
        let (_, post) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            author_session.token.as_str(),
            Some(json!({ "title": "我的帖子", "content": "正文" })),
        )
        .await;
        let post_id = id(&post);

        let (status, _) = call(
            &harness,
            "DELETE",
            format!("/channels/{post_id}"),
            other_session.token.as_str(),
            None,
        )
        .await;
        assert_eq!(status, Status::Forbidden);

        let (status, _) = call(
            &harness,
            "DELETE",
            format!("/channels/{post_id}"),
            author_session.token.as_str(),
            None,
        )
        .await;
        assert_eq!(status, Status::NoContent);
        assert!(harness.db.fetch_channel(&post_id).await.is_err());
    }

    /// Custom fork: a post's first message can't be deleted on its own, and an
    /// author who can't post in the forum any more can't edit the post either
    #[rocket::async_test]
    async fn forum_post_body_and_readonly() {
        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (_, author_session, author) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;
        for user in [&owner, &author] {
            Member::create(&harness.db, &server, user, None)
                .await
                .expect("member");
        }

        let (_, forum) = call(
            &harness,
            "POST",
            format!("/servers/{}/channels", server.id),
            owner_session.token.as_str(),
            Some(json!({ "name": "论坛", "forum": {} })),
        )
        .await;
        let forum_id = id(&forum);
        let (_, post) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            author_session.token.as_str(),
            Some(json!({ "title": "我的帖子", "content": "正文" })),
        )
        .await;
        let post_id = id(&post);
        let first_id = post["post"]["first_message"]
            .as_str()
            .expect("first_message")
            .to_string();

        // The body goes with the post: neither the author nor the owner can delete it alone
        for session in [&author_session, &owner_session] {
            let (status, _) = call(
                &harness,
                "DELETE",
                format!("/channels/{post_id}/messages/{first_id}"),
                session.token.as_str(),
                None,
            )
            .await;
            assert_eq!(status, Status::BadRequest);
        }
        let (status, _) = call(
            &harness,
            "DELETE",
            format!("/channels/{post_id}/messages/bulk"),
            owner_session.token.as_str(),
            Some(json!({ "ids": [first_id] })),
        )
        .await;
        assert_eq!(status, Status::BadRequest);

        // Make the forum read-only for everyone but the owner
        let (status, _) = call(
            &harness,
            "PUT",
            format!("/channels/{forum_id}/permissions/default"),
            owner_session.token.as_str(),
            Some(json!({ "permissions": { "allow": 0, "deny": ChannelPermission::SendMessage as u64 } })),
        )
        .await;
        assert_eq!(status, Status::Ok);

        let (status, _) = call(
            &harness,
            "PATCH",
            format!("/channels/{post_id}/post"),
            author_session.token.as_str(),
            Some(json!({ "title": "改个标题" })),
        )
        .await;
        assert_eq!(status, Status::Forbidden);

        let (status, _) = call(
            &harness,
            "PATCH",
            format!("/channels/{post_id}/post"),
            owner_session.token.as_str(),
            Some(json!({ "title": "管理员改的标题" })),
        )
        .await;
        assert_eq!(status, Status::Ok);
    }

    /// Fable review of PR 22: what create_post does where message_send has
    /// extra checks (slowmode, upload permission) and whether a failed body
    /// leaves a post behind. Prints findings; asserts only the safety ones.
    #[rocket::async_test]
    async fn forum_post_create_checks() {
        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (_, member_session, member) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;
        for user in [&owner, &member] {
            Member::create(&harness.db, &server, user, None)
                .await
                .expect("member");
        }
        let owner_token = owner_session.token.as_str();
        let member_token = member_session.token.as_str();

        let (_, forum) = call(
            &harness,
            "POST",
            format!("/servers/{}/channels", server.id),
            owner_token,
            Some(json!({ "name": "论坛", "forum": {} })),
        )
        .await;
        let forum_id = id(&forum);
        let count = |h: &TestHarness, f: String| {
            let db = h.db.clone();
            async move { db.fetch_all_posts(&f).await.expect("posts").len() }
        };

        // 1. A body that can't be sent must not leave a post behind
        let (status, body) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "附件不存在", "attachments": ["01NOSUCHFILE00000000000000"] })),
        )
        .await;
        println!("FABLE bad attachment -> {status} {}", body["type"]);
        assert_ne!(status, Status::Ok);
        assert_eq!(count(&harness, forum_id.clone()).await, 0);

        let (status, body) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "太长", "content": "长".repeat(2001) })),
        )
        .await;
        println!("FABLE too long -> {status} {}", body["type"]);
        assert_ne!(status, Status::Ok);
        assert_eq!(count(&harness, forum_id.clone()).await, 0);

        let (status, body) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "六个附件", "attachments": ["a", "b", "c", "d", "e", "f"] })),
        )
        .await;
        println!("FABLE six attachments -> {status} {}", body["type"]);
        assert_ne!(status, Status::Ok);
        assert_eq!(count(&harness, forum_id.clone()).await, 0);

        // @everyone without the permission
        let (status, body) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "at 所有人", "content": "@everyone 看这里" })),
        )
        .await;
        println!("FABLE @everyone by plain member -> {status} {}", body["type"]);
        assert_eq!(status, Status::Forbidden);
        assert_eq!(count(&harness, forum_id.clone()).await, 0);

        // 2. No upload permission + attachments
        let (status, _) = call(
            &harness,
            "PUT",
            format!("/channels/{forum_id}/permissions/default"),
            owner_token,
            Some(json!({ "permissions": { "allow": 0, "deny": ChannelPermission::UploadFiles as u64 } })),
        )
        .await;
        assert_eq!(status, Status::Ok);
        let before = count(&harness, forum_id.clone()).await;
        let (status, body) = call(
            &harness,
            "POST",
            format!("/channels/{forum_id}/posts"),
            member_token,
            Some(json!({ "title": "没上传权限", "content": "有字", "attachments": ["x"] })),
        )
        .await;
        println!("FABLE no upload permission -> {status} {}", body["type"]);
        assert_eq!(status, Status::Forbidden);
        assert_eq!(count(&harness, forum_id.clone()).await, before);

        // 3. Slowmode on the forum (copied to its posts)
        let (status, body) = call(
            &harness,
            "PATCH",
            format!("/channels/{forum_id}"),
            owner_token,
            Some(json!({ "slowmode": 60 })),
        )
        .await;
        println!("FABLE set forum slowmode -> {status} slowmode={}", body["slowmode"]);
        let mut made = vec![];
        for n in 0..3 {
            let (status, post) = call(
                &harness,
                "POST",
                format!("/channels/{forum_id}/posts"),
                member_token,
                Some(json!({ "title": format!("慢速 {n}"), "content": "正文" })),
            )
            .await;
            println!(
                "FABLE slowmode: post #{n} -> {status} {} post.slowmode={}",
                post["type"], post["slowmode"]
            );
            if status == Status::Ok {
                made.push(id(&post));
            }
        }
        if let Some(post_id) = made.first() {
            for n in 0..2 {
                let (status, reply) = call(
                    &harness,
                    "POST",
                    format!("/channels/{post_id}/messages"),
                    member_token,
                    Some(json!({ "content": format!("作者马上回 {n}") })),
                )
                .await;
                println!("FABLE slowmode: author reply #{n} right after posting -> {status} {}", reply["type"]);
            }
        }
    }
}
