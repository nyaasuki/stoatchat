//! Short-lived records for bot interactions (custom fork): slash command
//! runs, button / select menu clicks, and private messages a bot may still
//! edit. Kept in Redis for [`INTERACTION_TTL_SECS`].

use redis_kiss::{get_connection, redis, AsyncCommands};
use revolt_models::v0;
use revolt_result::{create_error, Result};
use serde::{Deserialize, Serialize};

/// How long a bot may answer an interaction, or edit a private message
pub const INTERACTION_TTL_SECS: u64 = 15 * 60;

/// What we remember about an interaction
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct StoredInteraction {
    pub bot: String,
    pub user: String,
    pub channel: String,
    /// Command name, or the label of the button / placeholder of the select menu
    pub command: String,
    /// Command or component (records from before components are commands)
    #[serde(default)]
    pub kind: v0::InteractionKind,
    /// Message the clicked component is on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// What we remember about a private message
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct StoredEphemeral {
    pub bot: String,
    pub user: String,
    pub channel: String,
}

async fn set(key: String, value: String) -> Result<()> {
    let mut conn = get_connection()
        .await
        .map_err(|_| create_error!(InternalError))?
        .into_inner();

    conn.set_options::<_, _, ()>(
        key,
        value,
        redis::SetOptions::default()
            .with_expiration(redis::SetExpiry::EX(INTERACTION_TTL_SECS as usize)),
    )
    .await
    .map_err(|_| create_error!(InternalError))
}

async fn get(key: String) -> Result<Option<String>> {
    let mut conn = get_connection()
        .await
        .map_err(|_| create_error!(InternalError))?
        .into_inner();

    conn.get(key)
        .await
        .map_err(|_| create_error!(InternalError))
}

/// Remember an interaction for [`INTERACTION_TTL_SECS`]
pub async fn store_interaction(id: &str, data: &StoredInteraction) -> Result<()> {
    let value = serde_json::to_string(data).map_err(|_| create_error!(InternalError))?;
    set(format!("interaction:{id}"), value).await
}

/// Look up an interaction; `None` if unknown or expired
pub async fn load_interaction(id: &str) -> Result<Option<StoredInteraction>> {
    Ok(get(format!("interaction:{id}"))
        .await?
        .and_then(|v| serde_json::from_str(&v).ok()))
}

/// Remember a private message so its bot can edit it for [`INTERACTION_TTL_SECS`]
pub async fn store_ephemeral(id: &str, data: &StoredEphemeral) -> Result<()> {
    let value = serde_json::to_string(data).map_err(|_| create_error!(InternalError))?;
    set(format!("ephemeral:{id}"), value).await
}

/// Look up a private message; `None` if unknown or too old to edit
pub async fn load_ephemeral(id: &str) -> Result<Option<StoredEphemeral>> {
    Ok(get(format!("ephemeral:{id}"))
        .await?
        .and_then(|v| serde_json::from_str(&v).ok()))
}

/// The interaction a bot's public reply answers: it must be this bot's and
/// happen in this channel
pub async fn interaction_for_reply(
    id: &str,
    bot: &str,
    channel: &str,
) -> Result<v0::MessageInteraction> {
    let stored = load_interaction(id)
        .await?
        .filter(|s| s.bot == bot && s.channel == channel)
        .ok_or_else(|| create_error!(UnknownInteraction))?;

    Ok(v0::MessageInteraction {
        id: id.to_string(),
        user: stored.user,
        kind: stored.kind,
        name: stored.command,
    })
}
