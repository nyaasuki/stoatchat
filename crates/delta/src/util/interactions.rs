//! Helpers for slash command invocations and private replies (custom fork).

use revolt_database::{util::permissions::DatabasePermissionQuery, Channel, Database, User};
use revolt_permissions::{calculate_channel_permissions, ChannelPermission, PermissionValue};
use revolt_result::{create_error, Result};

pub use revolt_database::util::interactions::{
    claim_first_answer, load_autocomplete, load_ephemeral, load_interaction, load_modal, mark_interaction_answered,
    store_autocomplete, store_ephemeral, store_interaction, store_modal, take_autocomplete,
    take_modal, ulid_age_secs, StoredAutocomplete, StoredEphemeral, StoredInteraction, StoredModal,
    AUTOCOMPLETE_WINDOW_SECS, INTERACTION_TTL_SECS, MODAL_WINDOW_SECS,
};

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
