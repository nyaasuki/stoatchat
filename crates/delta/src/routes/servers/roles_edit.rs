use revolt_database::{
    util::{permissions::DatabasePermissionQuery, reference::Reference},
    voice::{sync_voice_permissions, VoiceClient},
    AuditLogEntryAction, Channel, Database, FieldsRole, PartialRole, User, File
};
use revolt_models::v0;
use revolt_permissions::{
    calculate_server_permissions, is_self_assignable_allow, ChannelPermission,
};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
use validator::Validate;

use crate::util::audit_log_reason::AuditLogReason;

/// # Edit Role
///
/// Edit a role by its id.
#[openapi(tag = "Server Permissions")]
#[patch("/<target>/roles/<role_id>", data = "<data>", rank = 1)]
pub async fn edit(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    user: User,
    reason: AuditLogReason,
    target: Reference<'_>,
    role_id: String,
    data: Json<v0::DataEditRole>,
) -> Result<Json<v0::Role>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    let mut server = target.as_server(db).await?;
    let mut query = DatabasePermissionQuery::new(db, &user).server(&server);
    calculate_server_permissions(&mut query)
        .await
        .throw_if_lacking_channel_permission(ChannelPermission::ManageRole)?;

    let member_rank = query.get_member_rank().unwrap_or(i64::MIN);

    if let Some(mut role) = server.roles.remove(&role_id) {
        // Prevent us from editing roles above us
        if role.rank <= member_rank {
            return Err(create_error!(NotElevated));
        }

        let v0::DataEditRole {
            name,
            colour,
            hoist,
            icon,
            self_assignable,
            remove,
            ..
        } = data;

        // Members may only hand themselves roles that carry no authority
        if self_assignable == Some(true) && !role.self_assignable {
            if role.is_managed() {
                return Err(create_error!(InvalidOperation));
            }

            if !is_self_assignable_allow(role.permissions.a) {
                return Err(create_error!(SelfAssignableRoleTooPowerful));
            }

            for channel in db.fetch_channels(&server.channels).await? {
                if let Channel::TextChannel {
                    role_permissions, ..
                } = &channel
                {
                    if let Some(field) = role_permissions.get(&role_id) {
                        if !is_self_assignable_allow(field.a) {
                            return Err(create_error!(SelfAssignableRoleTooPowerful));
                        }
                    }
                }
            }
        }

        if remove.contains(&v0::FieldsRole::Icon) {
            if let Some(existing_icon) = &role.icon {
                db.mark_attachment_as_deleted(&existing_icon.id).await?;
            }
        }

        let mut final_icon = None;
        if let Some(icon_id) = icon {
            final_icon = Some(File::use_role_icon(db, &icon_id, &role_id, &user.id).await?);
        }

        let partial = PartialRole {
            name,
            colour,
            hoist,
            icon: final_icon,
            self_assignable,
            ..Default::default()
        };

        let remove = remove
            .into_iter()
            .map(Into::into)
            .collect::<Vec<FieldsRole>>();

        let before = role.generate_diff(&partial, &remove);

        let was_self_assignable = role.self_assignable;
        role.update(db, &server.id, partial.clone(), remove)
            .await?;

        // A role that stops being self-assignable may be given authority later,
        // so take it back from everyone now. Moderators can hand it out again on purpose.
        let revoked_self_assign = was_self_assignable && self_assignable == Some(false);
        if revoked_self_assign {
            let holders = db
                .fetch_all_members_with_roles(&server.id, &[role_id.clone()])
                .await?;
            db.remove_role_from_members(&server.id, &role_id).await?;
            for mut member in holders {
                member.roles.retain(|id| id != &role_id);
                member.publish_roles().await;
            }
        }

        AuditLogEntryAction::RoleEdit {
            role: role_id.clone(),
            before,
            after: partial,
        }
        .insert(db, server.id.clone(), reason, user.id, None)
        .await;

        // the role was taken out of `server.roles` above; put the edited one back so
        // permissions are worked out with it
        server.roles.insert(role_id.clone(), role.clone());

        // a role that stopped being self-assignable was just taken from its holders,
        // so filtering by it would match nobody: re-check everyone in the calls
        let role_filter = if revoked_self_assign {
            None
        } else {
            Some(role_id.as_str())
        };

        // the edit is saved: a voice sync failure must not fail the request
        for channel_id in &server.channels {
            let synced = async {
                let channel = Reference::from_unchecked(channel_id).as_channel(db).await?;
                sync_voice_permissions(db, voice_client, &channel, Some(&server), role_filter).await
            }
            .await;

            if let Err(error) = synced {
                log::warn!("voice permission sync for channel {channel_id} failed: {error:?}");
                revolt_config::capture_error(&error);
            }
        }

        Ok(Json(role.into()))
    } else {
        Err(create_error!(NotFound))
    }
}
