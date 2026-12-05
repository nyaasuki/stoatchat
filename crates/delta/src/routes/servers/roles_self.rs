use revolt_database::{
    util::reference::Reference,
    voice::{get_channel_node, get_user_voice_channel_in_server, sync_user_voice_permissions, VoiceClient},
    Database, PartialMember, User,
};
use revolt_models::v0;
use revolt_permissions::is_self_assignable_allow;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};

/// # Edit Own Roles
///
/// Give yourself self-assignable roles, or take them away.
///
/// Only roles marked as self-assignable can be used here,
/// and this only ever changes your own membership.
/// No `AssignRoles` permission is needed.
#[openapi(tag = "Server Members")]
#[patch("/<target>/self_roles", data = "<data>")]
pub async fn edit_self_roles(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataEditSelfRoles>,
) -> Result<Json<v0::Member>> {
    let data = data.into_inner();
    if data.add.len() + data.remove.len() > 100 {
        return Err(create_error!(FailedValidation {
            error: "too many roles".to_string()
        }));
    }

    let server = target.as_server(db).await?;
    let mut member = Reference::from_unchecked(&user.id)
        .as_member(db, &server.id)
        .await?;

    for role_id in data.add.iter().chain(data.remove.iter()) {
        let role = server
            .roles
            .get(role_id)
            .ok_or_else(|| create_error!(InvalidRole))?;

        // Also re-check the permissions in case the role was changed by other means
        if !role.self_assignable || role.is_managed() || !is_self_assignable_allow(role.permissions.a)
        {
            return Err(create_error!(RoleNotSelfAssignable));
        }
    }

    let mut roles = member.roles.clone();
    roles.retain(|id| !data.remove.contains(id));
    for id in data.add {
        if !roles.contains(&id) {
            roles.push(id);
        }
    }

    if roles == member.roles {
        return Ok(Json(member.into()));
    }

    member
        .update(
            db,
            PartialMember {
                roles: Some(roles),
                ..Default::default()
            },
            vec![],
        )
        .await?;

    // Roles can open or close voice permissions, so refresh them if we're in a call here
    if let Some(channel) = get_user_voice_channel_in_server(&user.id, &server.id).await? {
        if let Some(node) = get_channel_node(&channel).await? {
            let channel = Reference::from_unchecked(&channel).as_channel(db).await?;
            sync_user_voice_permissions(db, voice_client, &node, &user, &channel, Some(&server), None)
                .await?;
        }
    }

    Ok(Json(member.into()))
}

#[cfg(test)]
mod tests {
    use crate::util::test::TestHarness;
    use revolt_database::{Member, PartialRole};
    use revolt_models::v0;
    use revolt_permissions::{ChannelPermission, OverrideField};
    use revolt_result::{Error, ErrorType};
    use rocket::http::{Header, Status};

    #[rocket::async_test]
    async fn self_roles() {
        let harness = TestHarness::new().await;
        let (_, _, owner) = harness.new_user().await;
        let (_, session, user) = harness.new_user().await;

        let (server, _) = harness.new_server(&owner).await;
        Member::create(&harness.db, &server, &user, None)
            .await
            .expect("Failed to add member");

        let mut pickable = harness
            .new_role(
                &server,
                1,
                Some(OverrideField {
                    a: ChannelPermission::ViewChannel as i64,
                    d: 0,
                }),
            )
            .await;
        pickable
            .update(
                &harness.db,
                &server.id,
                PartialRole {
                    self_assignable: Some(true),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .expect("Failed to mark role");
        let plain = harness.new_role(&server, 2, None).await;

        // A self-assignable role can be taken
        let res = harness
            .client
            .patch(format!("/servers/{}/self_roles", server.id))
            .header(Header::new("x-session-token", session.token.clone()))
            .json(&v0::DataEditSelfRoles {
                add: vec![pickable.id.clone()],
                remove: vec![],
            })
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Ok);
        let member: v0::Member = res.into_json().await.unwrap();
        assert_eq!(member.roles, vec![pickable.id.clone()]);

        // Any other role can't
        let res = harness
            .client
            .patch(format!("/servers/{}/self_roles", server.id))
            .header(Header::new("x-session-token", session.token.clone()))
            .json(&v0::DataEditSelfRoles {
                add: vec![plain.id.clone()],
                remove: vec![],
            })
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Forbidden);
        assert!(matches!(
            res.into_json::<Error>().await.unwrap().error_type,
            ErrorType::RoleNotSelfAssignable
        ));

        // And it can be dropped again
        let res = harness
            .client
            .patch(format!("/servers/{}/self_roles", server.id))
            .header(Header::new("x-session-token", session.token))
            .json(&v0::DataEditSelfRoles {
                add: vec![],
                remove: vec![pickable.id.clone()],
            })
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Ok);
        let member: v0::Member = res.into_json().await.unwrap();
        assert!(member.roles.is_empty());
    }

    #[rocket::async_test]
    async fn self_assignable_roles_stay_harmless() {
        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;
        let channel = harness.new_channel(&server).await;

        // A role that can kick can't be made self-assignable
        let kicker = harness
            .new_role(
                &server,
                1,
                Some(OverrideField {
                    a: ChannelPermission::KickMembers as i64,
                    d: 0,
                }),
            )
            .await;
        let res = harness
            .client
            .patch(format!("/servers/{}/roles/{}", server.id, kicker.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&serde_json::json!({ "self_assignable": true }))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::BadRequest);
        assert!(matches!(
            res.into_json::<Error>().await.unwrap().error_type,
            ErrorType::SelfAssignableRoleTooPowerful
        ));

        // A plain one can
        let plain = harness.new_role(&server, 2, None).await;
        let res = harness
            .client
            .patch(format!("/servers/{}/roles/{}", server.id, plain.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&serde_json::json!({ "self_assignable": true }))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Ok);
        let role: v0::Role = res.into_json().await.unwrap();
        assert!(role.self_assignable);

        // ... and then can't be given authority, server-wide or in a channel
        let res = harness
            .client
            .put(format!("/servers/{}/permissions/{}", server.id, plain.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&serde_json::json!({ "permissions": { "allow": ChannelPermission::ManageMessages as u64, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::BadRequest);

        let res = harness
            .client
            .put(format!("/channels/{}/permissions/{}", channel.id(), plain.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&serde_json::json!({ "permissions": { "allow": ChannelPermission::BanMembers as u64, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::BadRequest);

        // Harmless permissions are fine
        let res = harness
            .client
            .put(format!("/channels/{}/permissions/{}", channel.id(), plain.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&serde_json::json!({ "permissions": { "allow": ChannelPermission::ViewChannel as u64, "deny": 0 } }))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Ok);

        // Onboarding options may only hand out self-assignable roles
        let onboarding = |role: &str| {
            serde_json::json!({ "onboarding": { "enabled": true, "questions": [
                { "id": "q", "title": "Q", "options": [{ "id": "o", "label": "O", "roles": [role] }] }
            ] } })
        };
        let res = harness
            .client
            .patch(format!("/servers/{}", server.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&onboarding(&kicker.id))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Forbidden);
        let res = harness
            .client
            .patch(format!("/servers/{}", server.id))
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .json(&onboarding(&plain.id))
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Ok);
        let saved: v0::Server = res.into_json().await.unwrap();
        assert_eq!(saved.onboarding.unwrap().questions[0].options[0].roles, vec![plain.id.clone()]);
    }

    #[rocket::async_test]
    async fn self_assignable_roles_do_not_raise_rank() {
        let harness = TestHarness::new().await;
        let (_, _, owner) = harness.new_user().await;
        let (_, _, user) = harness.new_user().await;
        let (server, _) = harness.new_server(&owner).await;
        let (mut member, _) = Member::create(&harness.db, &server, &user, None)
            .await
            .expect("Failed to add member");

        let mut top = harness.new_role(&server, 0, None).await;
        top.update(
            &harness.db,
            &server.id,
            PartialRole {
                self_assignable: Some(true),
                rank: Some(0),
                ..Default::default()
            },
            vec![],
        )
        .await
        .unwrap();
        member
            .update(
                &harness.db,
                revolt_database::PartialMember {
                    roles: Some(vec![top.id.clone()]),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .unwrap();

        let server = harness.db.fetch_server(&server.id).await.unwrap();
        assert_eq!(member.get_ranking(&server), i64::MAX);
    }
}
