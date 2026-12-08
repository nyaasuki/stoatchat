use crate::{
    revolt_result::Result, util::ChunkedDatabaseGenerator, Channel, FieldsChannel, PartialChannel,
};
use revolt_permissions::OverrideField;

#[cfg(feature = "mongodb")]
mod mongodb;
mod reference;

/// Which forum posts to list (custom fork)
#[derive(Debug, Clone, Default)]
pub struct PostQuery {
    /// Forum channel id
    pub forum: String,
    /// Sort by creation (post id) instead of latest activity (last message id)
    pub sort_created: bool,
    /// Only posts with this tag id
    pub tag: Option<String>,
    /// Only posts whose title contains this text (case-insensitive)
    pub title: Option<String>,
    /// Only posts whose sort key is below this value
    pub before: Option<String>,
    /// Page size
    pub limit: i64,
    /// Posts whose last activity is older than this message id are hidden
    pub hidden_before: Option<String>,
    /// List the hidden posts instead of the active ones
    pub hidden: bool,
}

#[async_trait]
pub trait AbstractChannels: Sync + Send {
    /// Insert a new channel in the database
    async fn insert_channel(&self, channel: &Channel) -> Result<()>;

    /// Fetch a channel from the database
    async fn fetch_channel(&self, channel_id: &str) -> Result<Channel>;

    /// Fetch all channels from the database
    async fn fetch_channels<'a>(&self, ids: &'a [String]) -> Result<Vec<Channel>>;

    /// Fetch all direct messages for a user
    async fn find_direct_messages(&self, user_id: &str) -> Result<Vec<Channel>>;

    // Fetch all group dms for a user
    async fn find_group_message_channels(
        &self,
        user_id: &str,
    ) -> Result<ChunkedDatabaseGenerator<Channel>>;

    // Fetch saved messages channel
    async fn find_saved_messages_channel(&self, user_id: &str) -> Result<Channel>;

    // Fetch direct message channel (DM or Saved Messages)
    async fn find_direct_message_channel(&self, user_a: &str, user_b: &str) -> Result<Channel>;

    /// Insert a user to a group
    async fn add_user_to_group(&self, channel_id: &str, user_id: &str) -> Result<()>;

    /// Insert channel role permissions
    async fn set_channel_role_permission(
        &self,
        channel_id: &str,
        role_id: &str,
        permissions: OverrideField,
    ) -> Result<()>;

    /// Set (`Some`) or remove (`None`) one member's permission override
    /// in a server channel (custom fork)
    async fn set_channel_user_permission(
        &self,
        channel_id: &str,
        user_id: &str,
        permissions: Option<OverrideField>,
    ) -> Result<()>;

    /// Remove a user's permission overrides from every channel of a server
    /// (custom fork; used when they leave, are kicked or banned)
    async fn remove_user_permissions_in_server(&self, server_id: &str, user_id: &str)
        -> Result<()>;

    // Update channel
    async fn update_channel(
        &self,
        id: &str,
        channel_id: &PartialChannel,
        remove: Vec<FieldsChannel>,
    ) -> Result<()>;

    // Remove a user from a group
    async fn remove_user_from_group(&self, channel_id: &str, user_id: &str) -> Result<()>;

    // Remove a user from all specified groups
    async fn remove_user_from_groups(&self, channel_ids: Vec<String>, user_id: &str) -> Result<()>;

    // Delete a channel
    async fn delete_channel(&self, channel_id: &Channel) -> Result<()>;

    // Fetch the last message in the channel
    // Used to update the last_message_id when the current last_message_id is deleted.
    async fn fetch_last_message(&self, channel_id: &str) -> Result<Option<String>>;

    // Update the last_message_id on the channel
    // Setting this to None will remove the last_message_id
    async fn update_last_messsage_id(
        &self,
        channel_id: &str,
        message_id: Option<&str>,
    ) -> Result<()>;

    /// Forum posts that have their first message, not pinned, newest first
    /// (custom fork)
    async fn fetch_posts(&self, query: &PostQuery) -> Result<Vec<Channel>>;

    /// Pinned posts of a forum (custom fork)
    async fn fetch_pinned_posts(&self, forum_id: &str) -> Result<Vec<Channel>>;

    /// How many unpinned posts were last active before `before` (custom fork)
    async fn count_hidden_posts(&self, forum_id: &str, before: &str) -> Result<u64>;

    /// Every post of a forum, with or without messages (custom fork)
    async fn fetch_all_posts(&self, forum_id: &str) -> Result<Vec<Channel>>;

    /// Record a post's first message if it has none yet; true if it was set
    /// (custom fork)
    async fn set_post_first_message(&self, post_id: &str, message_id: &str) -> Result<bool>;

    /// Number of messages in each of these posts (custom fork)
    async fn count_post_messages(
        &self,
        post_ids: &[String],
    ) -> Result<std::collections::HashMap<String, u64>>;
}
