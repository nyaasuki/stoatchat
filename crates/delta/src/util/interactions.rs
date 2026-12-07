//! Helpers for slash command invocations and private replies (custom fork).

use redis_kiss::{get_connection, redis, AsyncCommands};
use revolt_database::{util::permissions::DatabasePermissionQuery, Channel, Database, User};
use revolt_permissions::{calculate_channel_permissions, ChannelPermission, PermissionValue};
use revolt_result::{create_error, Result};
use serde::{Deserialize, Serialize};

/// How long a bot may answer an invocation privately
pub const INTERACTION_TTL_SECS: u64 = 15 * 60;

/// What we remember about an invocation
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct StoredInteraction {
    pub bot: String,
    pub user: String,
    pub channel: String,
    pub command: String,
}

fn key(id: &str) -> String {
    format!("interaction:{id}")
}

/// Remember an invocation for [`INTERACTION_TTL_SECS`]
pub async fn store_interaction(id: &str, data: &StoredInteraction) -> Result<()> {
    let value = serde_json::to_string(data).map_err(|_| create_error!(InternalError))?;
    let mut conn = get_connection()
        .await
        .map_err(|_| create_error!(InternalError))?
        .into_inner();

    conn.set_options::<_, _, ()>(
        key(id),
        value,
        redis::SetOptions::default()
            .with_expiration(redis::SetExpiry::EX(INTERACTION_TTL_SECS as usize)),
    )
    .await
    .map_err(|_| create_error!(InternalError))
}

/// Look up an invocation; `None` if unknown or expired
pub async fn load_interaction(id: &str) -> Result<Option<StoredInteraction>> {
    let mut conn = get_connection()
        .await
        .map_err(|_| create_error!(InternalError))?
        .into_inner();

    let value: Option<String> = conn
        .get(key(id))
        .await
        .map_err(|_| create_error!(InternalError))?;

    Ok(value.and_then(|v| serde_json::from_str(&v).ok()))
}

/// Channel permissions of `user` in `channel`, or `None` if the user is not
/// in the channel at all (not a server member / not a recipient).
pub async fn permissions_of(
    db: &Database,
    channel: &Channel,
    user: &User,
) -> Result<Option<PermissionValue>> {
    #[allow(deprecated)]
    match channel {
        Channel::TextChannel { server, .. } => {
            if db.fetch_member(server, &user.id).await.is_err() {
                return Ok(None);
            }
        }
        Channel::DirectMessage { recipients, .. } | Channel::Group { recipients, .. } => {
            if !recipients.contains(&user.id) {
                return Ok(None);
            }
        }
        Channel::SavedMessages { .. } => return Ok(None),
    }

    let mut query = DatabasePermissionQuery::new(db, user).channel(channel);
    Ok(Some(calculate_channel_permissions(&mut query).await))
}

/// Whether `user` is in the channel and can see it
pub async fn can_see_channel(db: &Database, channel: &Channel, user: &User) -> Result<bool> {
    Ok(permissions_of(db, channel, user)
        .await?
        .is_some_and(|p| p.has_channel_permission(ChannelPermission::ViewChannel)))
}

/// Whether `user` is in the channel and can both see it and send messages
pub async fn can_talk_in_channel(db: &Database, channel: &Channel, user: &User) -> Result<bool> {
    Ok(permissions_of(db, channel, user).await?.is_some_and(|p| {
        p.has_channel_permission(ChannelPermission::ViewChannel)
            && p.has_channel_permission(ChannelPermission::SendMessage)
    }))
}

/// Whether every bit in `bits` is a known channel permission
pub fn known_permission_bits(bits: i64) -> bool {
    bits >= 0
        && (0..64)
            .map(|i| 1u64 << i)
            .filter(|bit| bits as u64 & bit != 0)
            .all(|bit| ChannelPermission::try_from(bit).is_ok())
}
