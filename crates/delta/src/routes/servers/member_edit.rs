use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use once_cell::sync::Lazy;
use tokio::task::AbortHandle;

use revolt_database::{
    AuditLogEntryAction, Database, FieldsMember, File, PartialMember, Server, User,
    events::client::EventV1,
    iso8601_timestamp::{Duration, Timestamp},
    util::{
        permissions::{DatabasePermissionQuery, perms},
        reference::Reference,
    },
    voice::{
        UserVoiceChannel, VoiceClient, get_channel_node, get_user_voice_channel_in_server,
        set_channel_node, set_user_moved_from_voice, set_user_moved_to_voice,
        sync_user_voice_permissions,
    },
};
use revolt_models::v0;

use revolt_permissions::{
    ChannelPermission, calculate_channel_permissions, calculate_server_permissions,
};
use revolt_result::{Result, create_error};
use rocket::{State, form::validate::Contains, serde::json::Json};
use validator::Validate;

use crate::util::audit_log_reason::AuditLogReason;

/// # Edit Member
///
/// Edit a member by their id.
#[openapi(tag = "Server Members")]
#[patch("/<server_id>/members/<member_id>", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    user: User,
    reason: AuditLogReason,
    server_id: Reference<'_>,
    member_id: Reference<'_>,
    data: Json<v0::DataMemberEdit>,
) -> Result<Json<v0::Member>> {
    let mut data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    // Fetch server and member
    let server = server_id.as_server(db).await?;
    let target_user = member_id.as_user(db).await?;
    let mut member = member_id.as_member(db, &server.id).await?;

    // Fetch our currrent permissions
    let mut query = DatabasePermissionQuery::new(db, &user).server(&server);
    let permissions = calculate_server_permissions(&mut query).await;

    if server.owner != user.id
        && !user.privileged
        && db.fetch_member(&server.id, &user.id).await.is_err()
    {
        return Err(create_error!(NotElevated));
    }

    // Fetch target permissions
    let mut target_query = DatabasePermissionQuery::new(db, &target_user)
        .server(&server)
        .member(&member);
    let target_permissions = calculate_server_permissions(&mut target_query).await;

    // Check permissions in server
    if data.remove.contains(&v0::FieldsMember::JoinedAt) {
        return Err(create_error!(InvalidOperation));
    }

    if data.nickname.is_some() || data.remove.contains(&v0::FieldsMember::Nickname) {
        if user.id == member.id.user {
            permissions.throw_if_lacking_channel_permission(ChannelPermission::ChangeNickname)?;
        } else {
            permissions.throw_if_lacking_channel_permission(ChannelPermission::ManageNicknames)?;
        }
    }

    if (data.pronouns.is_some() || data.remove.contains(&v0::FieldsMember::Pronouns))
        && user.id != member.id.user
    {
        return Err(create_error!(InvalidOperation));
    }

    if data.avatar.is_some() || data.remove.contains(&v0::FieldsMember::Avatar) {
        if user.id == member.id.user {
            permissions.throw_if_lacking_channel_permission(ChannelPermission::ChangeAvatar)?;
        } else if data.remove.contains(&v0::FieldsMember::Avatar) {
            permissions.throw_if_lacking_channel_permission(ChannelPermission::RemoveAvatars)?;
        } else {
            return Err(create_error!(InvalidOperation));
        }
    }

    if data.roles.is_some() || data.remove.contains(&v0::FieldsMember::Roles) {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::AssignRoles)?;
    }

    if data.timeout.is_some() || data.remove.contains(&v0::FieldsMember::Timeout) {
        if data.timeout.is_some() {
            if member.id.user == user.id {
                return Err(create_error!(CannotTimeoutYourself));
            }

            if target_permissions.has_channel_permission(ChannelPermission::TimeoutMembers) {
                return Err(create_error!(IsElevated));
            }
        }

        if let Some(until) = &data.timeout
            && **until > *Timestamp::now_utc() + MAX_TIMEOUT
        {
            return Err(create_error!(FailedValidation {
                error: "timeout can be at most 28 days".to_string()
            }));
        }

        permissions.throw_if_lacking_channel_permission(ChannelPermission::TimeoutMembers)?;
    }

    if data.can_publish.is_some() || data.remove.contains(&v0::FieldsMember::CanPublish) {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::MuteMembers)?;
    }

    if data.can_receive.is_some() || data.remove.contains(&v0::FieldsMember::CanReceive) {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::DeafenMembers)?;
    }

    if data.voice_channel.is_some() && data.remove.contains(&v0::FieldsMember::VoiceChannel) {
        return Err(create_error!(InvalidOperation));
    }

    if data.voice_channel.is_some() || data.remove.contains(&v0::FieldsMember::VoiceChannel) {
        if !voice_client.is_enabled() {
            return Err(create_error!(LiveKitUnavailable));
        };

        if member.id.user != user.id {
            permissions.throw_if_lacking_channel_permission(ChannelPermission::MoveMembers)?;
        }
    }

    let new_voice_channel = if let Some(new_channel) = &data.voice_channel {
        // ensure the channel we are moving them to is in the server and is a voice channel

        let channel = Reference::from_unchecked(new_channel)
            .as_channel(db)
            .await
            .map_err(|_| create_error!(UnknownChannel))?;

        if channel.server().is_none_or(|v| v != member.id.server) {
            Err(create_error!(UnknownChannel))?
        }

        let channel_permissions =
            calculate_channel_permissions(&mut query.clone().channel(&channel)).await;
        channel_permissions.throw_if_lacking_channel_permission(ChannelPermission::Connect)?;

        if get_user_voice_channel_in_server(&target_user.id, &server.id)
            .await?
            .is_none()
        {
            Err(create_error!(NotConnected))?
        };

        Some(channel)
    } else {
        None
    };

    // Resolve our ranking
    let our_ranking = query.get_member_rank().unwrap_or(i64::MIN);

    // Check that we have permissions to act against this member
    if member.id.user != user.id
        && member.get_ranking(query.server_ref().as_ref().unwrap()) <= our_ranking
    {
        return Err(create_error!(NotElevated));
    }

    // Check permissions against roles in diff
    if let Some(roles) = &data.roles {
        let current_roles = member.roles.iter().collect::<HashSet<&String>>();

        let new_roles = roles.iter().collect::<HashSet<&String>>();
        let added_roles: Vec<&&String> = new_roles.difference(&current_roles).collect();

        for role_id in added_roles {
            if let Some(role) = server.roles.get(*role_id) {
                if role.rank <= our_ranking {
                    return Err(create_error!(NotElevated));
                }

                if role.is_managed() {
                    return Err(create_error!(InvalidOperation));
                }
            } else {
                return Err(create_error!(InvalidRole));
            }
        }

        data.roles = Some(new_roles.into_iter().cloned().collect()) // deduplicate the roles.
    }

    // Apply edits to the member object
    let v0::DataMemberEdit {
        nickname,
        pronouns,
        avatar,
        roles,
        timeout,
        remove,
        can_publish,
        can_receive,
        voice_channel: _,
    } = data;

    let mut partial = PartialMember {
        nickname,
        pronouns,
        roles,
        timeout,
        can_publish,
        can_receive,
        ..Default::default()
    };

    // 1. Remove fields from object
    if remove.contains(&v0::FieldsMember::Avatar)
        && let Some(avatar) = &member.avatar
    {
        db.mark_attachment_as_deleted(&avatar.id).await?;
    }

    // 2. Apply new avatar
    if let Some(avatar) = avatar {
        partial.avatar = Some(File::use_user_avatar(db, &avatar, &user.id, &user.id).await?);
    }

    let remove = remove
        .into_iter()
        .map(Into::into)
        .collect::<Vec<FieldsMember>>();

    let before = member.generate_diff(&partial, &remove);

    // roles and timeouts change what the member may do in a call
    let roles_or_timeout_changed = partial.roles.is_some()
        || partial.timeout.is_some()
        || remove.contains(&FieldsMember::Roles)
        || remove.contains(&FieldsMember::Timeout);
    let timeout_until = partial.timeout;

    member.update(db, partial.clone(), remove.clone()).await?;

    AuditLogEntryAction::MemberEdit {
        user: member.id.user.clone(),
        before,
        after: partial,
    }
    .insert(
        db,
        server.id.clone(),
        reason,
        user.id.clone(),
        Some(member.id.user.clone()),
    )
    .await;

    // nothing fires when a timeout runs out: sync again then, or a member still in
    // a call would stay muted until they rejoin (lost if the API restarts first).
    // Done before any voice handling so moving the member to another channel keeps it.
    if let Some(until) = timeout_until {
        schedule_timeout_resync(db, &server.id, &target_user.id, until);
    };

    if let Some(new_voice_channel) = new_voice_channel {
        if let Some(channel) = get_user_voice_channel_in_server(&target_user.id, &server.id).await?
        {
            let old_node = get_channel_node(&channel).await?.unwrap();

            let new_node = match get_channel_node(new_voice_channel.id()).await? {
                Some(node) => node,
                None => {
                    set_channel_node(new_voice_channel.id(), &old_node).await?;
                    old_node.clone()
                }
            };

            let new_user_voice_channel = UserVoiceChannel::from_channel(&new_voice_channel);
            let old_user_voice_channel = UserVoiceChannel {
                id: channel.clone(),
                server_id: new_user_voice_channel.server_id.clone(),
            };

            set_user_moved_from_voice(&channel, &new_user_voice_channel, &target_user.id).await?;
            set_user_moved_to_voice(
                new_voice_channel.id(),
                &old_user_voice_channel,
                &target_user.id,
            )
            .await?;

            let mut query = perms(db, &target_user).channel(&new_voice_channel);
            let permissions = calculate_channel_permissions(&mut query).await;

            voice_client
                .create_room(&new_node, &new_voice_channel)
                .await?;
            let token = voice_client
                .create_token(&new_node, db, &target_user, permissions, &new_voice_channel)
                .await?;

            voice_client
                .remove_user(&old_node, &target_user.id, &channel)
                .await?;

            EventV1::UserMoveVoiceChannel {
                node: new_node,
                from: channel,
                to: new_voice_channel.id().to_string(),
                token,
            }
            .p(target_user.id.clone())
            .await;
        };
    } else if can_publish.is_some()
        || can_receive.is_some()
        || remove.contains(FieldsMember::CanPublish)
        || remove.contains(FieldsMember::CanReceive)
        || roles_or_timeout_changed
    {
        // the member is already saved: a LiveKit hiccup must not turn this into an error
        if let Err(error) = resync_member(db, voice_client, &server, &target_user).await {
            log::warn!("voice permission sync for {} failed: {error:?}", target_user.id);
            revolt_config::capture_error(&error);
        }
    };

    if remove.contains(&FieldsMember::VoiceChannel)
        && let Some(channel) = get_user_voice_channel_in_server(&target_user.id, &server.id).await?
    {
        let node = get_channel_node(&channel).await?.unwrap();

        voice_client.remove_user(&node, &target_user.id, &channel).await?;
    };

    Ok(Json(member.into()))
}

/// Longest timeout a member can be given
const MAX_TIMEOUT: Duration = Duration::days(28);

/// A pending expiry resync: its id (so a finished task only clears its own entry),
/// when it wakes up, and how to cancel it
struct PendingResync {
    id: u64,
    wakes_at: Timestamp,
    task: AbortHandle,
}

/// At most one pending expiry resync per (server, member)
static TIMEOUT_RESYNCS: Lazy<Mutex<HashMap<(String, String), PendingResync>>> =
    Lazy::new(Default::default);
static NEXT_RESYNC_ID: AtomicU64 = AtomicU64::new(0);

/// Make sure a resync runs once the member's timeout is over.
///
/// The task re-reads the member when it wakes and keeps waiting while a (later) timeout is
/// still set, so it only has to wake no later than the real deadline: an earlier pending
/// task is kept, a later one is replaced. Lifting a timeout leaves the task alone; it wakes,
/// finds no timeout and resyncs, which is harmless and avoids racing a concurrent new timeout.
fn schedule_timeout_resync(db: &Database, server_id: &str, user_id: &str, until: Timestamp) {
    let key = (server_id.to_string(), user_id.to_string());
    let mut pending = TIMEOUT_RESYNCS.lock().unwrap_or_else(|e| e.into_inner());

    if let Some(current) = pending.get(&key) {
        if current.wakes_at <= until {
            return;
        }
        current.task.abort();
    }

    let id = NEXT_RESYNC_ID.fetch_add(1, Ordering::Relaxed);
    let db = db.clone();
    let task_key = key.clone();
    let task = tokio::spawn(async move {
        let result = wait_out_timeout(&db, &task_key.0, &task_key.1, until).await;

        {
            let mut pending = TIMEOUT_RESYNCS.lock().unwrap_or_else(|e| e.into_inner());
            if pending.get(&task_key).is_some_and(|p| p.id == id) {
                pending.remove(&task_key);
            }
        }

        if let Err(error) = result {
            log::warn!(
                "voice permission sync after timeout for {} failed: {error:?}",
                task_key.1
            );
            revolt_config::capture_error(&error);
        }
    });

    pending.insert(
        key,
        PendingResync {
            id,
            wakes_at: until,
            task: task.abort_handle(),
        },
    );
}

/// Sleep until the member's timeout is really over (following any later deadline set in
/// the meantime), then re-apply their voice permissions if they are still in a call
async fn wait_out_timeout(
    db: &Database,
    server_id: &str,
    user_id: &str,
    mut until: Timestamp,
) -> Result<()> {
    loop {
        let wait =
            std::time::Duration::try_from(*until - *Timestamp::now_utc()).unwrap_or_default();
        tokio::time::sleep(wait + std::time::Duration::from_secs(1)).await;

        let member = Reference::from_unchecked(user_id)
            .as_member(db, server_id)
            .await?;
        match member.timeout {
            Some(later) if *later > *Timestamp::now_utc() => until = later,
            _ => break,
        }
    }

    if get_user_voice_channel_in_server(user_id, server_id)
        .await?
        .is_none()
    {
        return Ok(());
    }

    let server = Reference::from_unchecked(server_id).as_server(db).await?;
    let user = Reference::from_unchecked(user_id).as_user(db).await?;
    let voice_client = VoiceClient::from_revolt_config().await;

    resync_member(db, &voice_client, &server, &user).await
}

/// Re-apply a member's voice permissions if they are in a call in this server
async fn resync_member(
    db: &Database,
    voice_client: &VoiceClient,
    server: &Server,
    user: &User,
) -> Result<()> {
    let Some(channel) = get_user_voice_channel_in_server(&user.id, &server.id).await? else {
        return Ok(());
    };

    let Some(node) = get_channel_node(&channel).await? else {
        return Ok(());
    };

    let channel = Reference::from_unchecked(&channel).as_channel(db).await?;

    sync_user_voice_permissions(db, voice_client, &node, user, &channel, Some(server), None).await
}
