use std::collections::HashMap;

use revolt_database::util::permissions::DatabasePermissionQuery;
use revolt_database::AuditLogEntryAction;
use revolt_database::{util::reference::Reference, Channel, Database, User};
use revolt_models::v0;
use revolt_permissions::{
    calculate_channel_permissions, calculate_server_permissions, is_self_assignable_allow,
    ChannelPermission, OverrideField,
};
use revolt_result::{create_error, Result};

use rocket::serde::json::Json;
use rocket::State;
use validator::Validate;

use crate::routes::channels::permissions_set_user::throw_if_cannot_deny;
use crate::util::audit_log_reason::AuditLogReason;

/// Most role / member permission entries a new channel may carry
const MAX_PERMISSION_ENTRIES: usize = 100;

/// # Create Channel
///
/// Create a new Text or Voice channel.
///
/// Custom fork: may carry `default_permissions`, `role_permissions` and
/// `user_permissions` so the channel is restricted from the moment it exists
/// (needs ManagePermissions; you can only allow what you have, only deny
/// members ranked below you, and must still see the channel).
#[openapi(tag = "Server Information")]
#[post("/<server>/channels", data = "<data>")]
pub async fn create_server_channel(
    db: &State<Database>,
    user: User,
    reason: AuditLogReason,
    server: Reference<'_>,
    data: Json<v0::DataCreateServerChannel>,
) -> Result<Json<v0::Channel>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    // Custom fork: forum settings must make sense, and a forum is a text channel
    if let Some(forum) = &data.forum {
        if data.voice.is_some() || matches!(data.channel_type, v0::LegacyServerChannelType::Voice) {
            return Err(create_error!(InvalidOperation));
        }
        crate::util::forum::validate_forum(forum)?;
    }

    let mut server = server.as_server(db).await?;
    let mut query = DatabasePermissionQuery::new(db, &user).server(&server);
    let permissions = calculate_server_permissions(&mut query).await;
    permissions.throw_if_lacking_channel_permission(ChannelPermission::ManageChannel)?;

    let role_permissions = data.role_permissions.clone().unwrap_or_default();
    let user_permissions = data.user_permissions.clone().unwrap_or_default();

    if data.default_permissions.is_some()
        || !role_permissions.is_empty()
        || !user_permissions.is_empty()
    {
        permissions.throw_if_lacking_channel_permission(ChannelPermission::ManagePermissions)?;

        if role_permissions.len() > MAX_PERMISSION_ENTRIES
            || user_permissions.len() > MAX_PERMISSION_ENTRIES
        {
            return Err(create_error!(FailedValidation {
                error: format!("at most {MAX_PERMISSION_ENTRIES} role and member entries each")
            }));
        }

        if let Some(value) = &data.default_permissions {
            permissions.throw_permission_override(None, value).await?;
        }

        let our_rank = query.get_member_rank().unwrap_or(i64::MIN);
        for (role_id, value) in &role_permissions {
            let role = server
                .roles
                .get(role_id)
                .ok_or_else(|| create_error!(InvalidRole))?;

            if server.owner != user.id && role.rank <= our_rank {
                return Err(create_error!(NotElevated));
            }

            if role.self_assignable && !is_self_assignable_allow(value.allow as i64) {
                return Err(create_error!(SelfAssignableRoleTooPowerful));
            }

            permissions.throw_permission_override(None, value).await?;
        }

        for (member_id, value) in &user_permissions {
            let member = db
                .fetch_member(&server.id, member_id)
                .await
                .map_err(|_| create_error!(UnknownUser))?;

            permissions.throw_permission_override(None, value).await?;
            throw_if_cannot_deny(&server, &user.id, our_rank, &member, value.deny)?;
        }

        // The creator must still be able to see what they made
        if server.owner != user.id {
            let preview = Channel::TextChannel {
                id: String::new(),
                server: server.id.clone(),
                name: data.name.clone(),
                description: None,
                icon: None,
                last_message_id: None,
                default_permissions: data.default_permissions.clone().map(Into::into),
                role_permissions: role_permissions
                    .iter()
                    .map(|(k, v)| (k.clone(), OverrideField::from(v.clone())))
                    .collect::<HashMap<_, _>>(),
                user_permissions: user_permissions
                    .iter()
                    .map(|(k, v)| (k.clone(), OverrideField::from(v.clone())))
                    .collect::<HashMap<_, _>>(),
                nsfw: false,
                voice: None,
                slowmode: None,
                announcement: false,
                forum: None,
                post: None,
            };

            let mut preview_query = DatabasePermissionQuery::new(db, &user)
                .channel(&preview)
                .server(&server);
            if !calculate_channel_permissions(&mut preview_query)
                .await
                .has_channel_permission(ChannelPermission::ViewChannel)
            {
                return Err(create_error!(CannotRemoveOwnChannelView));
            }
        }
    }

    let channel_name = data.name.clone();

    let channel = Channel::create_server_channel(db, &mut server, data, true).await?;

    AuditLogEntryAction::ChannelCreate {
        channel: channel.id().to_string(),
        name: channel_name,
    }
    .insert(db, server.id, reason, user.id, None)
    .await;

    Ok(Json(channel.into()))
}
