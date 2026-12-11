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

/// How long after an interaction starts a bot may still open a form for it
pub const MODAL_WINDOW_SECS: u64 = 15;

/// How long a bot has to answer a request for autocomplete suggestions
pub const AUTOCOMPLETE_WINDOW_SECS: u64 = 3;

/// A form a bot opened, waiting for the user to submit it
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct StoredModal {
    pub bot: String,
    pub user: String,
    pub channel: String,
    /// Interaction that opened the form
    pub interaction: String,
    /// The bot's id for the form
    pub custom_id: String,
    pub title: String,
    pub fields: Vec<v0::ModalField>,
    /// Message whose component opened the form, if any
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A request for autocomplete suggestions, waiting for the bot
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct StoredAutocomplete {
    pub bot: String,
    pub user: String,
    pub channel: String,
    pub option_type: v0::CommandOptionType,
}

async fn connection() -> Result<redis_kiss::Conn> {
    get_connection()
        .await
        .map_err(|_| create_error!(InternalError))
}

async fn set_for(key: String, value: String, secs: u64) -> Result<()> {
    let mut conn = connection().await?.into_inner();

    conn.set_options::<_, _, ()>(
        key,
        value,
        redis::SetOptions::default().with_expiration(redis::SetExpiry::EX(secs as usize)),
    )
    .await
    .map_err(|_| create_error!(InternalError))
}

async fn set(key: String, value: String) -> Result<()> {
    set_for(key, value, INTERACTION_TTL_SECS).await
}

/// Read and delete a key in one step, so only one caller gets it
async fn take(key: String) -> Result<Option<String>> {
    let mut conn = connection().await?.into_inner();

    let (value, _): (Option<String>, i64) = redis::pipe()
        .atomic()
        .get(&key)
        .del(&key)
        .query_async(&mut conn)
        .await
        .map_err(|_| create_error!(InternalError))?;

    Ok(value)
}

async fn get(key: String) -> Result<Option<String>> {
    let mut conn = connection().await?.into_inner();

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

/// Note that the bot has answered an interaction (private reply, public
/// reply, defer or form), so it can no longer open a form for it
pub async fn mark_interaction_answered(id: &str) -> Result<()> {
    set(format!("interaction_answered:{id}"), "1".to_string()).await
}

/// Claim the first answer to an interaction; `false` if the bot already
/// answered it some other way
pub async fn claim_first_answer(id: &str) -> Result<bool> {
    let mut conn = connection().await?.into_inner();

    let set: Option<String> = conn
        .set_options(
            format!("interaction_answered:{id}"),
            "1",
            redis::SetOptions::default()
                .conditional_set(redis::ExistenceCheck::NX)
                .with_expiration(redis::SetExpiry::EX(INTERACTION_TTL_SECS as usize)),
        )
        .await
        .map_err(|_| create_error!(InternalError))?;

    Ok(set.is_some())
}

/// Remember a form for [`INTERACTION_TTL_SECS`]
pub async fn store_modal(id: &str, data: &StoredModal) -> Result<()> {
    let value = serde_json::to_string(data).map_err(|_| create_error!(InternalError))?;
    set(format!("modal:{id}"), value).await
}

/// Look up a form without using it up; `None` if unknown or expired
pub async fn load_modal(id: &str) -> Result<Option<StoredModal>> {
    Ok(get(format!("modal:{id}"))
        .await?
        .and_then(|v| serde_json::from_str(&v).ok()))
}

/// Use up a form: only the first submit gets it
pub async fn take_modal(id: &str) -> Result<Option<StoredModal>> {
    Ok(take(format!("modal:{id}"))
        .await?
        .and_then(|v| serde_json::from_str(&v).ok()))
}

/// Remember a request for suggestions for a little longer than the bot has
/// to answer it (the answer route checks the age itself)
pub async fn store_autocomplete(id: &str, data: &StoredAutocomplete) -> Result<()> {
    let value = serde_json::to_string(data).map_err(|_| create_error!(InternalError))?;
    set_for(
        format!("autocomplete:{id}"),
        value,
        AUTOCOMPLETE_WINDOW_SECS + 2,
    )
    .await
}

/// Look up a request for suggestions without using it up
pub async fn load_autocomplete(id: &str) -> Result<Option<StoredAutocomplete>> {
    Ok(get(format!("autocomplete:{id}"))
        .await?
        .and_then(|v| serde_json::from_str(&v).ok()))
}

/// Use up a request for suggestions: only the first answer gets through
pub async fn take_autocomplete(id: &str) -> Result<Option<StoredAutocomplete>> {
    Ok(take(format!("autocomplete:{id}"))
        .await?
        .and_then(|v| serde_json::from_str(&v).ok()))
}

/// Seconds since the ULID `id` was made; `None` if it isn't a ULID
pub fn ulid_age_secs(id: &str) -> Option<f64> {
    let made = ulid::Ulid::from_string(id).ok()?.datetime();
    Some(
        std::time::SystemTime::now()
            .duration_since(made)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
    )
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
