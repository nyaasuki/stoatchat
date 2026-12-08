use revolt_database::{
    events::client::EventV1,
    util::reference::Reference,
    voice::{
        get_voice_state, is_in_voice_channel, update_voice_state, UserVoiceChannel, VoiceClient,
    },
    Database, User,
};
use revolt_models::v0::{self, PartialUserVoiceState};
use revolt_result::{create_error, Result};

use rocket::{serde::json::Json, State};
use rocket_empty::EmptyResponse;

/// # Edit Voice State
///
/// Changes your own voice state in the call you are connected to in this channel,
/// so everyone who can see the channel sees it (e.g. that you have deafened yourself).
/// Returns NotConnected if you aren't in this channel's call.
///
/// Joining (or rejoining) a call always starts with `is_receiving: true`,
/// so clients send this again after they reconnect.
#[openapi(tag = "Voice")]
#[patch("/<target>/voice_state", data = "<data>")]
pub async fn edit_voice_state(
    db: &State<Database>,
    voice_client: &State<VoiceClient>,
    user: User,
    target: Reference<'_>,
    data: Json<v0::DataEditVoiceState>,
) -> Result<EmptyResponse> {
    if !voice_client.is_enabled() {
        return Err(create_error!(LiveKitUnavailable));
    }

    let channel = target.as_channel(db).await?;
    if channel.voice().is_none() {
        return Err(create_error!(NotAVoiceChannel));
    }

    let user_voice_channel = UserVoiceChannel::from_channel(&channel);

    // Voice state keys are `user:server` in servers, so they also read back while you're in
    // another voice channel of the same server: check you're in this one first.
    if !is_in_voice_channel(&user.id, &user_voice_channel).await? {
        return Err(create_error!(NotConnected));
    }

    let Some(state) = get_voice_state(&user_voice_channel, &user.id).await? else {
        return Err(create_error!(NotConnected));
    };

    let v0::DataEditVoiceState { is_receiving } = data.into_inner();

    let partial = PartialUserVoiceState {
        is_receiving: is_receiving.filter(|value| *value != state.is_receiving),
        ..Default::default()
    };

    if partial.is_receiving.is_none() {
        return Ok(EmptyResponse);
    }

    update_voice_state(&user_voice_channel, &user.id, &partial).await?;

    EventV1::UserVoiceStateUpdate {
        id: user.id.clone(),
        channel_id: channel.id().to_string(),
        data: partial,
    }
    .p(channel.id().to_string())
    .await;

    Ok(EmptyResponse)
}
