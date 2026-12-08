//! Per-member channel permission overrides (custom fork), like Discord's
//! member permission overwrites. Applied after role overrides.

use revolt_database::{
    events::client::EventV1,
    util::{permissions::DatabasePermissionQuery, reference::Reference},
    voice::{
        is_in_voice_channel, remove_user_from_voice_channel, sync_voice_permissions,
        UserVoiceChannel, VoiceClient,
    },
    AuditLogEntryAction, Channel, Database, Member, PartialChannel, Server, User,
};
use revolt_models::v0;
use revolt_permissions::{
    calculate_channel_permissions, ChannelPermission, Override, OverrideField, PermissionQuery,
    PermissionValue,
};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};

use crate::util::audit_log_reason::AuditLogReason;

/// Most member entries one channel may carry (same as when creating a channel)
pub const MAX_USER_PERMISSIONS: usize = 100;

/// What `user` can do in `channel` (as it is now)
async fn channel_permissions(db: &Database, channel: &Channel, user: &User) -> PermissionValue {
    let mut query = DatabasePermissionQuery::new(db, user).channel(channel);
    calculate_channel_permissions(&mut query).await
}

/// Denying someone something needs authority over them, like editing their
/// roles: a non-owner may only add deny bits for members ranked below them
/// (or for themselves). Allows aren't limited, so a bot can still let a
/// higher-ranked member into a room.
pub fn throw_if_cannot_deny(
    server: &Server,
    caller_id: &str,
    caller_rank: i64,
    target: &Member,
    added_deny: u64,
) -> Result<()> {
    if added_deny == 0 || server.owner == caller_id || target.id.user == caller_id {
        return Ok(());
    }

    if server.owner == target.id.user || target.get_ranking(server) <= caller_rank {
        return Err(create_error!(NotElevated));
    }

    Ok(())
}

/// Shared checks and the actual change for set / remove
async fn apply_user_override(
    db: &Database,
    voice_client: &VoiceClient,
    user: User,
    reason: AuditLogReason,
    target: Reference<'_>,
    member_id: String,
    next: Option<Override>,
) -> Result<Channel> {
    let mut channel = target.as_channel(db).await?;
    // Custom fork: a post uses its forum's permissions; set them on the forum
    if matches!(channel, revolt_database::Channel::TextChannel { post: Some(_), .. }) {
        return Err(create_error!(InvalidOperation));
    }
    let Channel::TextChannel {
        server: server_id,
        user_permissions,
        ..
    } = &channel
    else {
        return Err(create_error!(InvalidOperation));
    };
    let server_id = server_id.clone();
    let current: Option<Override> = user_permissions.get(&member_id).map(|v| (*v).into());
    let entries = user_permissions.len();

    let mut query = DatabasePermissionQuery::new(db, &user).channel(&channel);
    let permissions = calculate_channel_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ManagePermissions)?;
    query.set_server_from_channel().await;
    let caller_rank = query.get_member_rank().unwrap_or(i64::MIN);

    // Nothing to remove: no change, no event, no audit entry
    if next.is_none() && current.is_none() {
        return Ok(channel);
    }

    // Like Discord: you can only grant what you have yourself.
    // Removing an override counts as moving every bit back to neutral.
    permissions
        .throw_permission_override(current.clone(), &next.clone().unwrap_or_default())
        .await?;

    let server = db.fetch_server(&server_id).await?;

    // Setting needs a current member; removing doesn't, so a leftover entry
    // for someone who already left can still be cleared.
    let member = db.fetch_member(&server_id, &member_id).await.ok();
    let member_user = db.fetch_user(&member_id).await.ok();
    if let Some(next) = &next {
        let (Some(member), Some(_)) = (&member, &member_user) else {
            return Err(create_error!(NotFound));
        };

        let added_deny = next.deny & !current.as_ref().map(|c| c.deny).unwrap_or(0);
        throw_if_cannot_deny(&server, &user.id, caller_rank, member, added_deny)?;

        if current.is_none() && entries >= MAX_USER_PERMISSIONS {
            return Err(create_error!(FailedValidation {
                error: format!("at most {MAX_USER_PERMISSIONS} member entries per channel")
            }));
        }
    }

    let mut after = channel.clone();
    if let Channel::TextChannel {
        user_permissions, ..
    } = &mut after
    {
        match &next {
            Some(value) => {
                user_permissions.insert(member_id.clone(), value.clone().into());
            }
            None => {
                user_permissions.remove(&member_id);
            }
        }
    }

    // Don't let a non-owner lock themselves out
    if member_id == user.id
        && !channel_permissions(db, &after, &user)
            .await
            .has_channel_permission(ChannelPermission::ViewChannel)
    {
        return Err(create_error!(CannotRemoveOwnChannelView));
    }

    let could_see = match &member_user {
        Some(u) => channel_permissions(db, &channel, u)
            .await
            .has_channel_permission(ChannelPermission::ViewChannel),
        None => false,
    };

    let before = channel.generate_diff(
        &PartialChannel {
            user_permissions: Some(match &after {
                Channel::TextChannel {
                    user_permissions, ..
                } => user_permissions.clone(),
                _ => unreachable!(),
            }),
            ..Default::default()
        },
        &[],
    );

    // Writes this one entry, then re-reads the channel so the event carries
    // what's stored now (including concurrent changes to other members)
    channel
        .set_user_permission(db, &member_id, next.map(OverrideField::from))
        .await?;

    let partial = PartialChannel {
        user_permissions: match &channel {
            Channel::TextChannel {
                user_permissions, ..
            } => Some(user_permissions.clone()),
            _ => None,
        },
        ..Default::default()
    };

    if let Some(member_user) = &member_user {
        let now = channel_permissions(db, &channel, member_user).await;

        // A member who only now sees the channel isn't subscribed to its topic
        // yet: nudge their own sessions, which turn this into ChannelCreate.
        if !could_see && now.has_channel_permission(ChannelPermission::ViewChannel) {
            EventV1::ChannelUpdate {
                id: channel.id().to_string(),
                data: partial.clone().into(),
                clear: vec![],
            }
            .p(format!("{member_id}!"))
            .await;
        }

        // Shut out of a call they're in: take them out, not just mute them
        if !now.has_channel_permission(ChannelPermission::ViewChannel)
            || !now.has_channel_permission(ChannelPermission::Connect)
        {
            let voice_channel = UserVoiceChannel::from_channel(&channel);
            if is_in_voice_channel(&member_id, &voice_channel)
                .await
                .unwrap_or(false)
            {
                if let Err(e) =
                    remove_user_from_voice_channel(voice_client, &voice_channel, &member_id).await
                {
                    log::warn!(
                        "couldn't remove {member_id} from voice in {}: {e:?}",
                        channel.id()
                    );
                }
            }
        }
    }

    sync_voice_permissions(db, voice_client, &channel, Some(&server), None).await?;

    AuditLogEntryAction::ChannelEdit {
        channel: channel.id().to_string(),
        before,
        after: partial,
    }
    .insert(db, server_id, reason, user.id, None)
    .await;

    Ok(channel)
}

/// # Set Member Permission
///
/// Sets permissions for one member in this channel, applied after role
/// permissions. Needs ManagePermissions; you can only allow permissions you
/// have yourself, and only add denies for members ranked below you (the
/// owner can do anything). At most 100 member entries per channel.
/// Channel must be a `TextChannel`. (Custom fork.)
#[openapi(tag = "Channel Permissions")]
#[put("/<target>/permissions/users/<member_id>", data = "<data>")]
pub async fn set_user_permissions(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    user: User,
    reason: AuditLogReason,
    target: Reference<'_>,
    member_id: String,
    data: Json<v0::DataSetRolePermissions>,
) -> Result<Json<v0::Channel>> {
    let channel = apply_user_override(
        db,
        voice_client,
        user,
        reason,
        target,
        member_id,
        Some(data.into_inner().permissions),
    )
    .await?;

    Ok(Json(channel.into()))
}

/// # Remove Member Permission
///
/// Removes one member's permission override from this channel. Works for
/// people who already left the server; removing a missing entry is a no-op.
/// (Custom fork.)
#[openapi(tag = "Channel Permissions")]
#[delete("/<target>/permissions/users/<member_id>")]
pub async fn remove_user_permissions(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    user: User,
    reason: AuditLogReason,
    target: Reference<'_>,
    member_id: String,
) -> Result<Json<v0::Channel>> {
    let channel =
        apply_user_override(db, voice_client, user, reason, target, member_id, None).await?;

    Ok(Json(channel.into()))
}

#[cfg(test)]
mod tests {
    use crate::util::test::{PubSubTestHelper, TestHarness};
    use revolt_database::{
        events::client::EventV1, util::bulk_permissions::BulkDatabasePermissionQuery,
        util::permissions::DatabasePermissionQuery, Channel, Member, PartialMember,
        RemovalIntention, User,
    };
    use revolt_models::v0;
    use revolt_permissions::{calculate_channel_permissions, ChannelPermission, OverrideField};
    use rocket::http::{Header, Status};
    use serde_json::json;

    const VIEW: u64 = ChannelPermission::ViewChannel as u64;

    async fn can_view(harness: &TestHarness, channel_id: &str, user: &User) -> bool {
        let channel = harness.db.fetch_channel(channel_id).await.unwrap();
        let mut query = DatabasePermissionQuery::new(&harness.db, user).channel(&channel);
        calculate_channel_permissions(&mut query)
            .await
            .has_channel_permission(ChannelPermission::ViewChannel)
    }

    #[rocket::async_test]
    async fn private_channel_lifecycle() {
        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (_, a_session, a) = harness.new_user().await;
        let (_, mod_session, moderator) = harness.new_user().await;
        let (_, _, b) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;

        Member::create(&harness.db, &server, &a, None).await.unwrap();
        Member::create(&harness.db, &server, &b, None).await.unwrap();
        let (mut mod_member, _) = Member::create(&harness.db, &server, &moderator, None)
            .await
            .unwrap();

        // Moderator: may manage channels and permissions, but has no Video
        let mod_role = harness
            .new_role(
                &server,
                0,
                Some(OverrideField {
                    a: (ChannelPermission::ManageChannel as i64)
                        | (ChannelPermission::ManagePermissions as i64),
                    d: ChannelPermission::Video as i64,
                }),
            )
            .await;
        mod_member
            .update(
                &harness.db,
                PartialMember {
                    roles: Some(vec![mod_role.id.clone()]),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .unwrap();

        // Create a channel that is private from the start
        let response = harness
            .client
            .post(format!("/servers/{}/channels", server.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({
                "name": "secret",
                "default_permissions": { "allow": 0, "deny": VIEW },
                "user_permissions": {
                    (a.id.clone()): { "allow": VIEW, "deny": 0 },
                    (moderator.id.clone()): { "allow": VIEW, "deny": 0 }
                }
            }))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let channel: v0::Channel = response.into_json().await.unwrap();
        let channel_id = channel.id().to_string();

        assert!(can_view(&harness, &channel_id, &a).await);
        assert!(can_view(&harness, &channel_id, &moderator).await);
        assert!(!can_view(&harness, &channel_id, &b).await);

        // Bulk calculation agrees
        let db_channel: Channel = harness.db.fetch_channel(&channel_id).await.unwrap();
        let members = harness.db.fetch_all_members(&server.id).await.unwrap();
        let seen = BulkDatabasePermissionQuery::from_server_id(&harness.db, &server.id)
            .await
            .channel(&db_channel)
            .members(&members)
            .members_can_see_channel()
            .await;
        assert_eq!(seen.get(&a.id), Some(&true));
        assert_eq!(seen.get(&b.id), Some(&false));

        // Creating a channel that hides itself from its creator is refused
        let response = harness
            .client
            .post(format!("/servers/{}/channels", server.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "name": "oops", "default_permissions": { "allow": 0, "deny": VIEW } }))
            .dispatch()
            .await;
        assert_ne!(response.status(), Status::Ok);

        // Plain members can't add overrides
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", b.id))
            .header(Header::new("x-session-token", a_session.token.clone()))
            .json(&json!({ "permissions": { "allow": VIEW, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Forbidden);

        // The moderator can't hand out Video, which they don't have
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", b.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "permissions": { "allow": VIEW | ChannelPermission::Video as u64, "deny": 0 } }))
            .dispatch()
            .await;
        assert_ne!(response.status(), Status::Ok);

        // ...nor lock themselves out
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", moderator.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "permissions": { "allow": 0, "deny": VIEW } }))
            .dispatch()
            .await;
        assert_ne!(response.status(), Status::Ok);

        // Letting B in tells B's own sessions
        let mut b_topic = PubSubTestHelper::new(&format!("{}!", b.id)).await;
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", b.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "permissions": { "allow": VIEW, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        assert!(can_view(&harness, &channel_id, &b).await);
        let event = b_topic
            .wait_for_event(|e| matches!(e, EventV1::ChannelUpdate { id, .. } if id == &channel_id))
            .await;
        let EventV1::ChannelUpdate { data, .. } = event else {
            unreachable!()
        };
        assert!(data.user_permissions.unwrap().contains_key(&b.id));

        // Removing A's override shuts A out
        let response = harness
            .client
            .delete(format!("/channels/{channel_id}/permissions/users/{}", a.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        assert!(!can_view(&harness, &channel_id, &a).await);

        // Overrides for non-members are refused
        let (_, _, outsider) = harness.new_user().await;
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", outsider.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&json!({ "permissions": { "allow": VIEW, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NotFound);

        // Denying someone needs authority over them (S1): the moderator may
        // deny B (no roles) but not a higher-ranked member
        let (_, _, boss) = harness.new_user().await;
        let (mut boss_member, _) = Member::create(&harness.db, &server, &boss, None)
            .await
            .unwrap();
        let boss_role = harness.new_role(&server, -1, None).await;
        boss_member
            .update(
                &harness.db,
                PartialMember {
                    roles: Some(vec![boss_role.id.clone()]),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .unwrap();
        let send = ChannelPermission::SendMessage as u64;
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", boss.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "permissions": { "allow": 0, "deny": send } }))
            .dispatch()
            .await;
        assert_ne!(response.status(), Status::Ok);
        // ...allowing them in is fine
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", boss.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "permissions": { "allow": VIEW, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let response = harness
            .client
            .put(format!("/channels/{channel_id}/permissions/users/{}", b.id))
            .header(Header::new("x-session-token", mod_session.token.clone()))
            .json(&json!({ "permissions": { "allow": VIEW, "deny": send } }))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);

        // A leftover entry for someone no longer in the server can still be
        // removed (S5), and removing a missing entry is a no-op
        let mut db_channel = harness.db.fetch_channel(&channel_id).await.unwrap();
        db_channel
            .set_user_permission(&harness.db, &outsider.id, Some(OverrideField { a: VIEW as i64, d: 0 }))
            .await
            .unwrap();
        for _ in 0..2 {
            let response = harness
                .client
                .delete(format!("/channels/{channel_id}/permissions/users/{}", outsider.id))
                .header(Header::new("x-session-token", owner_session.token.clone()))
                .dispatch()
                .await;
            assert_eq!(response.status(), Status::Ok);
        }
        match harness.db.fetch_channel(&channel_id).await.unwrap() {
            Channel::TextChannel {
                user_permissions, ..
            } => assert!(!user_permissions.contains_key(&outsider.id)),
            _ => unreachable!(),
        }

        // Leaving the server drops B's override
        let b_member = harness.db.fetch_member(&server.id, &b.id).await.unwrap();
        b_member
            .remove(&harness.db, &server, RemovalIntention::Leave, true)
            .await
            .unwrap();
        match harness.db.fetch_channel(&channel_id).await.unwrap() {
            Channel::TextChannel {
                user_permissions, ..
            } => assert!(!user_permissions.contains_key(&b.id)),
            _ => unreachable!(),
        }
    }
}
