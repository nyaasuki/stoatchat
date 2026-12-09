//! Custom fork: forum channel helpers shared by the channel and post routes.

use std::collections::HashSet;

use revolt_database::Channel;
use revolt_models::v0;
use revolt_result::{create_error, Result};

/// Inactivity timeouts a forum may choose (minutes): 1 hour, 1 day, 3 days, 1 week
pub const AUTO_HIDE_CHOICES: [u64; 4] = [60, 1440, 4320, 10080];

fn invalid(what: &str) -> revolt_result::Error {
    create_error!(FailedValidation {
        error: format!("forum: {what}")
    })
}

/// Check forum settings sent by a client
pub fn validate_forum(forum: &v0::ForumSettings) -> Result<()> {
    if forum.tags.len() > 20 {
        return Err(invalid("at most 20 tags"));
    }

    let mut ids = HashSet::new();
    for tag in &forum.tags {
        if tag.id.is_empty() || tag.id.len() > 32 || !ids.insert(tag.id.as_str()) {
            return Err(invalid("tag ids must be unique, 1-32 characters"));
        }
        let name = tag.name.trim().chars().count();
        if name == 0 || name > 20 {
            return Err(invalid("tag names must be 1-20 characters"));
        }
        if tag.emoji.as_ref().is_some_and(|emoji| emoji.is_empty() || emoji.len() > 128) {
            return Err(invalid("tag emoji too long"));
        }
    }

    if forum.require_tag && forum.tags.is_empty() {
        return Err(invalid("a required tag needs at least one tag"));
    }

    if forum
        .guidelines
        .as_ref()
        .is_some_and(|text| text.chars().count() > 2000)
    {
        return Err(invalid("guidelines are at most 2000 characters"));
    }

    if forum
        .default_reaction
        .as_ref()
        .is_some_and(|emoji| emoji.is_empty() || emoji.len() > 128)
    {
        return Err(invalid("default reaction too long"));
    }

    if forum
        .auto_hide
        .is_some_and(|minutes| !AUTO_HIDE_CHOICES.contains(&minutes))
    {
        return Err(invalid("auto_hide must be 60, 1440, 4320 or 10080 minutes"));
    }

    Ok(())
}

/// Check the tags chosen for a post: they must exist in the forum, and
/// moderated tags can only be changed by moderators. `before` is the post's
/// current tags (empty for a new post).
pub fn validate_post_tags(
    forum: &v0::ForumSettings,
    tags: &[String],
    before: &[String],
    moderator: bool,
) -> Result<()> {
    if tags.len() > 5 {
        return Err(invalid("at most 5 tags per post"));
    }

    let unique: HashSet<&String> = tags.iter().collect();
    if unique.len() != tags.len() {
        return Err(invalid("duplicate tag"));
    }

    for id in tags.iter().chain(before.iter()) {
        let added_or_removed = tags.contains(id) != before.contains(id);
        if !added_or_removed {
            continue;
        }
        match forum.tags.iter().find(|tag| &tag.id == id) {
            // a tag deleted from the forum can always be taken off
            None if !tags.contains(id) => {}
            None => return Err(invalid("unknown tag")),
            Some(tag) if tag.moderated && !moderator => {
                return Err(create_error!(MissingPermission {
                    permission: "ManageMessages".to_string()
                }))
            }
            Some(_) => {}
        }
    }

    if forum.require_tag && tags.is_empty() {
        return Err(invalid("this forum requires a tag"));
    }

    Ok(())
}

/// The forum settings of a forum channel
pub fn forum_settings(channel: &Channel) -> Option<&v0::ForumSettings> {
    match channel {
        Channel::TextChannel {
            forum: Some(forum), ..
        } => Some(forum),
        _ => None,
    }
}

/// The post information of a post channel
pub fn post_info(channel: &Channel) -> Option<&v0::PostInfo> {
    match channel {
        Channel::TextChannel {
            post: Some(post), ..
        } => Some(post),
        _ => None,
    }
}
