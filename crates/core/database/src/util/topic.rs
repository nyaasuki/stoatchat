//! Custom fork: which event topic a channel's events go to.
//!
//! Forum posts are not subscribed to one by one (they are not in the server's
//! channel list and not sent in Ready). Everything that happens inside a post
//! is published on its forum's topic instead, so everyone who can see the
//! forum receives it; permissions of a post are the forum's anyway.

use std::num::NonZeroUsize;

use std::sync::Mutex;
use once_cell::sync::Lazy;

use crate::{Channel, Database};

/// channel id -> forum id for posts, `None` for every other channel.
/// Neither ever changes for a channel, so entries never go stale.
static TOPICS: Lazy<Mutex<lru::LruCache<String, Option<String>>>> =
    Lazy::new(|| Mutex::new(lru::LruCache::new(NonZeroUsize::new(20_000).unwrap())));

/// Remember a channel we already have in hand (saves a lookup later)
pub fn remember_channel_topic(channel: &Channel) {
    if let Ok(mut topics) = TOPICS.lock() {
        topics.put(channel.id().to_string(), post_forum(channel));
    }
}

/// The forum a post channel belongs to, if it is one
pub fn post_forum(channel: &Channel) -> Option<String> {
    match channel {
        Channel::TextChannel {
            post: Some(post), ..
        } => Some(post.forum.clone()),
        _ => None,
    }
}

/// Topic for events about this channel and the messages in it
pub fn topic_of(channel: &Channel) -> String {
    post_forum(channel).unwrap_or_else(|| channel.id().to_string())
}

/// Topic for events about the channel with this id
pub async fn channel_topic(db: &Database, channel_id: &str) -> String {
    let known = TOPICS
        .lock()
        .ok()
        .and_then(|mut topics| topics.get(channel_id).cloned());
    if let Some(known) = known {
        return known.unwrap_or_else(|| channel_id.to_string());
    }

    match db.fetch_channel(channel_id).await {
        Ok(channel) => {
            remember_channel_topic(&channel);
            topic_of(&channel)
        }
        // Unknown channel: nobody else could be listening anywhere else
        Err(_) => channel_id.to_string(),
    }
}
