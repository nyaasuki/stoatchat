use std::collections::hash_map::Entry;

use super::{AbstractChannels, PostQuery};
use crate::util::ChunkedDatabaseGenerator;
use crate::ReferenceDb;
use crate::{Channel, FieldsChannel, PartialChannel};
use revolt_permissions::OverrideField;
use revolt_result::Result;

#[async_trait]
impl AbstractChannels for ReferenceDb {
    /// Insert a new channel in the database
    async fn insert_channel(&self, channel: &Channel) -> Result<()> {
        let mut channels = self.channels.lock().await;
        if let Entry::Vacant(entry) = channels.entry(channel.id().to_string()) {
            entry.insert(channel.clone());
            Ok(())
        } else {
            Err(create_database_error!("insert", "channel"))
        }
    }

    /// Fetch a channel from the database
    async fn fetch_channel(&self, channel_id: &str) -> Result<Channel> {
        let channels = self.channels.lock().await;
        channels
            .get(channel_id)
            .cloned()
            .ok_or_else(|| create_error!(NotFound))
    }

    /// Fetch all channels from the database
    async fn fetch_channels<'a>(&self, ids: &'a [String]) -> Result<Vec<Channel>> {
        let channels = self.channels.lock().await;
        ids.iter()
            .map(|id| {
                channels
                    .get(id)
                    .cloned()
                    .ok_or_else(|| create_error!(NotFound))
            })
            .collect()
    }

    /// Fetch all direct messages for a user
    async fn find_direct_messages(&self, user_id: &str) -> Result<Vec<Channel>> {
        let channels = self.channels.lock().await;
        Ok(channels
            .values()
            .filter(|channel| channel.contains_user(user_id))
            .cloned()
            .collect())
    }

    // Fetch all group dms for a user
    async fn find_group_message_channels(
        &self,
        user_id: &str,
    ) -> Result<ChunkedDatabaseGenerator<Channel>> {
        let channels = self.channels.lock().await;
        let groups = channels
            .values()
            .filter(|channel| match channel {
                Channel::Group { recipients, .. } => {
                    recipients.iter().any(|recipient| recipient == user_id)
                }
                _ => false,
            })
            .cloned()
            .collect();

        Ok(ChunkedDatabaseGenerator::new_reference(groups))
    }

    // Fetch saved messages channel
    async fn find_saved_messages_channel(&self, user_id: &str) -> Result<Channel> {
        let channels = self.channels.lock().await;
        channels
            .get(user_id)
            .cloned()
            .ok_or_else(|| create_database_error!("fetch", "channel"))
    }

    // Fetch direct message channel (DM or Saved Messages)
    async fn find_direct_message_channel(&self, user_a: &str, user_b: &str) -> Result<Channel> {
        let channels = self.channels.lock().await;
        for (_, data) in channels.iter() {
            if data.contains_user(user_a) && data.contains_user(user_b) {
                return Ok(data.to_owned());
            }
        }
        Err(create_error!(NotFound))
    }
    /// Insert a user to a group
    async fn add_user_to_group(&self, channel_id: &str, user_id: &str) -> Result<()> {
        let mut channels = self.channels.lock().await;

        if let Some(Channel::Group { recipients, .. }) = channels.get_mut(channel_id) {
            recipients.push(String::from(user_id));
            Ok(())
        } else {
            Err(create_error!(InvalidOperation))
        }
    }
    /// Set or remove one member's permission override
    async fn set_channel_user_permission(
        &self,
        channel_id: &str,
        user_id: &str,
        permissions: Option<OverrideField>,
    ) -> Result<()> {
        let mut channels = self.channels.lock().await;

        match channels.get_mut(channel_id) {
            Some(Channel::TextChannel {
                user_permissions, ..
            }) => {
                match permissions {
                    Some(permissions) => {
                        user_permissions.insert(String::from(user_id), permissions);
                    }
                    None => {
                        user_permissions.remove(user_id);
                    }
                }

                Ok(())
            }
            _ => Err(create_error!(NotFound)),
        }
    }

    /// Remove a user's permission overrides from every channel of a server
    async fn remove_user_permissions_in_server(
        &self,
        server_id: &str,
        user_id: &str,
    ) -> Result<()> {
        let mut channels = self.channels.lock().await;
        for channel in channels.values_mut() {
            if let Channel::TextChannel {
                server,
                user_permissions,
                ..
            } = channel
            {
                if server == server_id {
                    user_permissions.remove(user_id);
                }
            }
        }

        Ok(())
    }

    /// Insert channel role permissions
    async fn set_channel_role_permission(
        &self,
        channel_id: &str,
        role_id: &str,
        permissions: OverrideField,
    ) -> Result<()> {
        let mut channels = self.channels.lock().await;

        if let Some(mut channel) = channels.get_mut(channel_id) {
            match &mut channel {
                Channel::TextChannel {
                    role_permissions, ..
                } => {
                    role_permissions.remove(role_id);
                    role_permissions.insert(String::from(role_id), permissions);

                    Ok(())
                }
                _ => Err(create_error!(NotFound)),
            }
        } else {
            Err(create_error!(NotFound))
        }
    }

    // Update channel
    async fn update_channel(
        &self,
        id: &str,
        channel: &PartialChannel,
        remove: Vec<FieldsChannel>,
    ) -> Result<()> {
        let mut channels = self.channels.lock().await;
        if let Some(channel_data) = channels.get_mut(id) {
            channel_data.apply_options(channel.to_owned());
            channel_data.remove_fields(remove);
            Ok(())
        } else {
            Err(create_error!(NotFound))
        }
    }

    // Remove a user from a group
    async fn remove_user_from_group(&self, channel: &str, user: &str) -> Result<()> {
        let mut channels = self.channels.lock().await;
        if let Some(Channel::Group { recipients, .. }) = channels.get_mut(channel) {
            if let Some(index) = recipients.iter().position(|recipient| recipient == user) {
                recipients.remove(index);
                return Ok(());
            } else {
                return Err(create_error!(NotFound));
            }
        }
        Err(create_error!(NotFound))
    }

    // Remove a user from all specified groups
    async fn remove_user_from_groups(&self, channel_ids: Vec<String>, user_id: &str) -> Result<()> {
        let mut channels = self.channels.lock().await;

        for channel_id in channel_ids {
            if let Some(Channel::Group { recipients, .. }) = channels.get_mut(&channel_id) {
                recipients.retain(|recipient| recipient != user_id);
            }
        }

        Ok(())
    }

    // Delete a channel
    async fn delete_channel(&self, channel: &Channel) -> Result<()> {
        if let Channel::TextChannel { id, server, .. } = channel {
            let mut servers = self.servers.lock().await;
            if let Some(server) = servers.get_mut(server) {
                server.channels.retain(|channel| channel != id);
                if let Some(onboarding) = &mut server.onboarding {
                    if onboarding.rules_channel.as_ref() == Some(id) {
                        onboarding.rules_channel = None;
                    }
                }
            }
        }

        let mut channels = self.channels.lock().await;
        if channels.remove(channel.id()).is_some() {
            Ok(())
        } else {
            Err(create_error!(NotFound))
        }
    }

    async fn fetch_last_message(&self, channel_id: &str) -> Result<Option<String>> {
        let messages = self.messages.lock().await;
        let mut channel_messages: Vec<&crate::Message> = messages
            .iter()
            .filter(|(_, msg)| msg.channel == channel_id)
            .map(|(_, msg)| msg)
            .collect();

        channel_messages.sort_unstable_by_key(|msg| &msg.id);
        Ok(channel_messages.last().map(|msg| msg.id.clone()).or(None))
    }

    async fn update_last_messsage_id(
        &self,
        channel_id: &str,
        message_id: Option<&str>,
    ) -> Result<()> {
        let mut channels = self.channels.lock().await;
        let channel = channels
            .get_mut(channel_id)
            .ok_or_else(|| create_error!(NotFound))?;

        match channel {
            Channel::DirectMessage {
                last_message_id, ..
            }
            | Channel::Group {
                last_message_id, ..
            }
            | Channel::TextChannel {
                last_message_id, ..
            } => *last_message_id = message_id.map(|id| id.to_string()),
            _ => (),
        };
        Ok(())
    }

    async fn fetch_posts(&self, query: &PostQuery) -> Result<Vec<Channel>> {
        let channels = self.channels.lock().await;
        let key = |channel: &Channel| -> Option<String> {
            match channel {
                Channel::TextChannel {
                    id, last_message_id, ..
                } => {
                    if query.sort_created {
                        Some(id.clone())
                    } else {
                        last_message_id.clone()
                    }
                }
                _ => None,
            }
        };
        let mut posts: Vec<Channel> = channels
            .values()
            .filter(|channel| match channel {
                Channel::TextChannel {
                    post: Some(post),
                    last_message_id,
                    ..
                } => {
                    post.forum == query.forum
                        && !post.pinned
                        && post.first_message.is_some()
                        && query.tag.as_ref().is_none_or(|tag| post.tags.contains(tag))
                        && query.title.as_ref().is_none_or(|title| {
                            post.title.to_lowercase().contains(&title.to_lowercase())
                        })
                        && query.hidden_before.as_ref().is_none_or(|threshold| {
                            let active = last_message_id.as_deref().unwrap_or_default()
                                >= threshold.as_str();
                            active != query.hidden
                        })
                }
                _ => false,
            })
            .filter(|channel| {
                query
                    .before
                    .as_ref()
                    .is_none_or(|before| key(channel).is_some_and(|k| &k < before))
            })
            .cloned()
            .collect();
        posts.sort_by_key(|channel| std::cmp::Reverse(key(channel)));
        posts.truncate(query.limit.max(0) as usize);
        Ok(posts)
    }

    async fn fetch_pinned_posts(&self, forum_id: &str) -> Result<Vec<Channel>> {
        let channels = self.channels.lock().await;
        let mut posts: Vec<Channel> = channels
            .values()
            .filter(|channel| {
                matches!(channel, Channel::TextChannel { post: Some(post), .. } if post.forum == forum_id && post.pinned)
            })
            .cloned()
            .collect();
        posts.sort_by(|a, b| b.id().cmp(a.id()));
        Ok(posts)
    }

    async fn count_hidden_posts(&self, forum_id: &str, before: &str) -> Result<u64> {
        let channels = self.channels.lock().await;
        Ok(channels
            .values()
            .filter(|channel| {
                matches!(channel, Channel::TextChannel { post: Some(post), last_message_id, .. }
                    if post.forum == forum_id && !post.pinned && post.first_message.is_some()
                        && last_message_id.as_deref().unwrap_or_default() < before)
            })
            .count() as u64)
    }

    async fn fetch_all_posts(&self, forum_id: &str) -> Result<Vec<Channel>> {
        let channels = self.channels.lock().await;
        Ok(channels
            .values()
            .filter(|channel| {
                matches!(channel, Channel::TextChannel { post: Some(post), .. } if post.forum == forum_id)
            })
            .cloned()
            .collect())
    }

    async fn set_post_first_message(&self, post_id: &str, message_id: &str) -> Result<bool> {
        let mut channels = self.channels.lock().await;
        if let Some(Channel::TextChannel {
            post: Some(post), ..
        }) = channels.get_mut(post_id)
        {
            if post.first_message.is_none() {
                post.first_message = Some(message_id.to_string());
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn count_post_messages(
        &self,
        post_ids: &[String],
    ) -> Result<std::collections::HashMap<String, u64>> {
        let messages = self.messages.lock().await;
        let mut counts = std::collections::HashMap::new();
        for message in messages.values() {
            if post_ids.contains(&message.channel) {
                *counts.entry(message.channel.clone()).or_insert(0) += 1;
            }
        }
        Ok(counts)
    }
}
