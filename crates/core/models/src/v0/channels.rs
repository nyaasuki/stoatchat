#![allow(deprecated)]
use super::{File, UserVoiceState};

use revolt_permissions::{Override, OverrideField};
use std::collections::{HashMap, HashSet};

#[cfg(feature = "rocket")]
use rocket::FromForm;

auto_derived!(
    /// Channel
    #[serde(tag = "channel_type")]
    pub enum Channel {
        /// Personal "Saved Notes" channel which allows users to save messages
        SavedMessages {
            /// Unique Id
            #[cfg_attr(feature = "serde", serde(rename = "_id"))]
            id: String,
            /// Id of the user this channel belongs to
            user: String,
        },
        /// Direct message channel between two users
        DirectMessage {
            /// Unique Id
            #[cfg_attr(feature = "serde", serde(rename = "_id"))]
            id: String,

            /// Whether this direct message channel is currently open on both sides
            active: bool,
            /// 2-tuple of user ids participating in direct message
            recipients: Vec<String>,
            /// Id of the last message sent in this channel
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            last_message_id: Option<String>,
        },
        /// Group channel between 1 or more participants
        Group {
            /// Unique Id
            #[cfg_attr(feature = "serde", serde(rename = "_id"))]
            id: String,

            /// Display name of the channel
            name: String,
            /// User id of the owner of the group
            owner: String,
            /// Channel description
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            description: Option<String>,
            /// Array of user ids participating in channel
            recipients: Vec<String>,

            /// Custom icon attachment
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            icon: Option<File>,
            /// Id of the last message sent in this channel
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            last_message_id: Option<String>,

            /// Permissions assigned to members of this group
            /// (does not apply to the owner of the group)
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            permissions: Option<i64>,

            /// Whether this group is marked as not safe for work
            #[cfg_attr(
                feature = "serde",
                serde(skip_serializing_if = "crate::if_false", default)
            )]
            nsfw: bool,
        },
        /// Text channel belonging to a server
        TextChannel {
            /// Unique Id
            #[cfg_attr(feature = "serde", serde(rename = "_id"))]
            id: String,
            /// Id of the server this channel belongs to
            server: String,

            /// Display name of the channel
            name: String,
            /// Channel description
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            description: Option<String>,

            /// Custom icon attachment
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            icon: Option<File>,
            /// Id of the last message sent in this channel
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            last_message_id: Option<String>,

            /// Default permissions assigned to users in this channel
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            default_permissions: Option<OverrideField>,
            /// Permissions assigned based on role to this channel
            #[cfg_attr(
                feature = "serde",
                serde(
                    default = "HashMap::<String, OverrideField>::new",
                    skip_serializing_if = "HashMap::<String, OverrideField>::is_empty"
                )
            )]
            role_permissions: HashMap<String, OverrideField>,
            /// Permissions assigned to single members in this channel, keyed by user id
            /// (custom fork; applied after role permissions)
            #[cfg_attr(
                feature = "serde",
                serde(
                    default = "HashMap::<String, OverrideField>::new",
                    skip_serializing_if = "HashMap::<String, OverrideField>::is_empty"
                )
            )]
            user_permissions: HashMap<String, OverrideField>,

            /// Whether this channel is marked as not safe for work
            #[cfg_attr(
                feature = "serde",
                serde(skip_serializing_if = "crate::if_false", default)
            )]
            nsfw: bool,

            /// Voice Information for when this channel is also a voice channel
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            voice: Option<VoiceInformation>,

            /// The channel's slowmode delay in seconds
            #[serde(skip_serializing_if = "Option::is_none")]
            slowmode: Option<u64>,

            /// Whether this is an announcement channel (custom fork).
            ///
            /// Only a marker for clients (icon, default notification level,
            /// read-only hint); who may post is still decided by permissions.
            #[cfg_attr(
                feature = "serde",
                serde(skip_serializing_if = "crate::if_false", default)
            )]
            announcement: bool,

            /// Forum settings (custom fork): this channel is a forum, messages
            /// are posted in its posts instead of the channel itself
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            forum: Option<ForumSettings>,

            /// Post information (custom fork): this channel is a post in a forum.
            /// Posts are not listed in `server.channels`; fetch them with
            /// `GET /channels/{forum}/posts`. Permissions come from the forum.
            #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
            post: Option<PostInfo>,
        },
    }

    /// Forum settings (custom fork)
    #[derive(Default)]
    pub struct ForumSettings {
        /// Tags posts can carry (at most 20)
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub tags: Vec<ForumTag>,
        /// Whether a new post must pick at least one tag
        #[serde(default, skip_serializing_if = "crate::if_false")]
        pub require_tag: bool,
        /// Guidelines shown when writing a new post
        #[serde(skip_serializing_if = "Option::is_none")]
        pub guidelines: Option<String>,
        /// Sort posts by creation instead of latest activity by default
        #[serde(default, skip_serializing_if = "crate::if_false")]
        pub sort_by_created: bool,
        /// Show posts as a gallery by default
        #[serde(default, skip_serializing_if = "crate::if_false")]
        pub gallery: bool,
        /// Reaction offered under the first message of every post
        #[serde(skip_serializing_if = "Option::is_none")]
        pub default_reaction: Option<String>,
        /// Minutes without activity after which a post is hidden from the list
        #[serde(skip_serializing_if = "Option::is_none")]
        pub auto_hide: Option<u64>,
    }

    /// Forum tag (custom fork)
    pub struct ForumTag {
        /// Tag id, unique inside the forum
        pub id: String,
        /// Tag name
        pub name: String,
        /// Emoji shown before the name
        #[serde(skip_serializing_if = "Option::is_none")]
        pub emoji: Option<String>,
        /// Only members who can manage messages may add or remove this tag
        #[serde(default, skip_serializing_if = "crate::if_false")]
        pub moderated: bool,
    }

    /// Post information (custom fork)
    pub struct PostInfo {
        /// Id of the forum this post is in
        pub forum: String,
        /// Post title
        pub title: String,
        /// Ids of the forum tags on this post
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub tags: Vec<String>,
        /// Id of the user who started the post
        pub author: String,
        /// Pinned to the top of the forum
        #[serde(default, skip_serializing_if = "crate::if_false")]
        pub pinned: bool,
        /// Closed: only members who can manage messages may still reply
        #[serde(default, skip_serializing_if = "crate::if_false")]
        pub closed: bool,
        /// Id of the message marked as the answer
        #[serde(skip_serializing_if = "Option::is_none")]
        pub answer: Option<String>,
        /// Id of the first message (the post body)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub first_message: Option<String>,
    }

    /// Voice information for a channel
    #[derive(Default)]
    #[cfg_attr(feature = "validator", derive(validator::Validate))]
    pub struct VoiceInformation {
        /// Maximium amount of users allowed in the voice channel at once
        #[cfg_attr(feature = "validator", validate(range(min = 1)))]
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub max_users: Option<usize>,
    }

    /// Partial representation of a channel
    #[derive(Default)]
    pub struct PartialChannel {
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub name: Option<String>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub owner: Option<String>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub description: Option<String>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub icon: Option<File>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub nsfw: Option<bool>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub active: Option<bool>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub permissions: Option<i64>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub role_permissions: Option<HashMap<String, OverrideField>>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub user_permissions: Option<HashMap<String, OverrideField>>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub default_permissions: Option<OverrideField>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub last_message_id: Option<String>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub voice: Option<VoiceInformation>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub slowmode: Option<u64>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub announcement: Option<bool>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub forum: Option<ForumSettings>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        pub post: Option<PostInfo>,
    }

    /// Optional fields on channel object
    pub enum FieldsChannel {
        Description,
        Icon,
        DefaultPermissions,
        Voice,
        Slowmode,
    }

    /// New webhook information
    #[cfg_attr(feature = "validator", derive(validator::Validate))]
    pub struct DataEditChannel {
        /// Channel name
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub name: Option<String>,

        /// Channel description
        #[cfg_attr(feature = "validator", validate(length(min = 0, max = 1024)))]
        pub description: Option<String>,

        /// Group owner
        pub owner: Option<String>,

        /// Icon
        ///
        /// Provide an Autumn attachment Id.
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 128)))]
        pub icon: Option<String>,

        /// Whether this channel is age-restricted
        pub nsfw: Option<bool>,

        /// Whether this channel is archived
        pub archived: Option<bool>,

        /// Voice Information for voice channels
        pub voice: Option<VoiceInformation>,

        /// The channel's slow mode delay in seconds, up to 6 hours
        #[cfg_attr(feature = "validator", validate(range(min = 0, max = 21600)))]
        pub slowmode: Option<u64>,

        /// Whether this is an announcement channel (custom fork)
        pub announcement: Option<bool>,

        /// Forum settings (custom fork); only on forums, replaces the whole settings
        pub forum: Option<ForumSettings>,

        /// Fields to remove from channel
        #[cfg_attr(feature = "serde", serde(default))]
        pub remove: Vec<FieldsChannel>,
    }

    /// Create new group
    #[derive(Default)]
    #[cfg_attr(feature = "validator", derive(validator::Validate))]
    pub struct DataCreateGroup {
        /// Group name
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub name: String,
        /// Group description
        #[cfg_attr(feature = "validator", validate(length(min = 0, max = 1024)))]
        pub description: Option<String>,
        /// Group icon
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 128)))]
        pub icon: Option<String>,
        /// Array of user IDs to add to the group
        ///
        /// Must be friends with these users.
        #[cfg_attr(feature = "validator", validate(length(min = 0, max = 49)))]
        #[serde(default)]
        pub users: HashSet<String>,
        /// Whether this group is age-restricted
        #[serde(skip_serializing_if = "Option::is_none")]
        pub nsfw: Option<bool>,
    }

    /// Server Channel Type
    #[derive(Default)]
    pub enum LegacyServerChannelType {
        /// Text Channel
        #[default]
        Text,
        /// Voice Channel
        Voice,
    }

    /// Create new server channel
    #[derive(Default)]
    #[cfg_attr(feature = "validator", derive(validator::Validate))]
    pub struct DataCreateServerChannel {
        /// Channel type
        #[serde(rename = "type", default = "LegacyServerChannelType::default")]
        pub channel_type: LegacyServerChannelType,
        /// Channel name
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 32)))]
        pub name: String,
        /// Channel description
        #[cfg_attr(feature = "validator", validate(length(min = 0, max = 1024)))]
        pub description: Option<String>,
        /// Whether this channel is age restricted
        #[serde(skip_serializing_if = "Option::is_none")]
        pub nsfw: Option<bool>,

        /// Voice Information for when this channel is also a voice channel
        #[serde(skip_serializing_if = "Option::is_none")]
        pub voice: Option<VoiceInformation>,
        /// Whether this is an announcement channel (custom fork)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub announcement: Option<bool>,
        /// Make this a forum with these settings (custom fork)
        #[serde(skip_serializing_if = "Option::is_none")]
        pub forum: Option<ForumSettings>,
        /// Default permissions for everyone in the new channel (custom fork).
        /// Any of the three permission fields needs ManagePermissions; you can
        /// only allow or deny permissions you have, and you must still be able
        /// to see the channel afterwards.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub default_permissions: Option<Override>,
        /// Permissions per role id (custom fork); roles must rank below yours
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub role_permissions: Option<HashMap<String, Override>>,
        /// Permissions per member user id (custom fork)
        #[serde(skip_serializing_if = "Option::is_none", default)]
        pub user_permissions: Option<HashMap<String, Override>>,
    }

    /// New default permissions
    #[serde(untagged)]
    pub enum DataDefaultChannelPermissions {
        Value {
            /// Permission values to set for members in a `Group`
            permissions: u64,
        },
        Field {
            /// Allow / deny values to set for members in this server channel
            permissions: Override,
        },
    }

    /// New role permissions
    pub struct DataSetRolePermissions {
        /// Allow / deny values to set for this role
        pub permissions: Override,
    }

    /// New post in a forum (custom fork). The body (text, attachments or
    /// both) is sent with it and becomes the post's first message; a post
    /// without a body is refused.
    #[cfg_attr(feature = "validator", derive(validator::Validate))]
    pub struct DataCreatePost {
        /// Post title
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub title: String,
        /// Forum tag ids
        #[serde(default)]
        #[cfg_attr(feature = "validator", validate(length(max = 5)))]
        pub tags: Vec<String>,
        /// Post body text
        #[serde(default)]
        pub content: Option<String>,
        /// Attachment ids for the post body
        #[serde(default)]
        pub attachments: Option<Vec<String>>,
    }

    /// Edit a post (custom fork)
    #[derive(Default)]
    #[cfg_attr(feature = "validator", derive(validator::Validate))]
    pub struct DataEditPost {
        /// New title (author or moderators)
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub title: Option<String>,
        /// New tag ids (author or moderators; moderated tags need moderators)
        #[cfg_attr(feature = "validator", validate(length(max = 5)))]
        pub tags: Option<Vec<String>>,
        /// Pin or unpin (moderators)
        pub pinned: Option<bool>,
        /// Close or reopen (moderators)
        pub closed: Option<bool>,
        /// Mark a message in this post as the answer (author or moderators)
        pub answer: Option<String>,
        /// Clear the answer (author or moderators)
        #[serde(default)]
        pub remove_answer: bool,
    }

    /// Query options for listing posts (custom fork)
    #[cfg_attr(feature = "rocket", derive(FromForm))]
    #[derive(Default)]
    pub struct OptionsQueryPosts {
        /// `activity` (default unless the forum says otherwise) or `created`
        pub sort: Option<String>,
        /// Only posts with this tag id
        pub tag: Option<String>,
        /// Only posts whose title contains this text
        pub query: Option<String>,
        /// Cursor: the `cursor` value of the last post of the previous page
        pub before: Option<String>,
        /// Page size, 1–50 (default 25)
        pub limit: Option<i64>,
        /// List the posts hidden for inactivity instead of the active ones
        pub hidden: Option<bool>,
    }

    /// A page of forum posts (custom fork)
    pub struct ForumPosts {
        /// Pinned posts (first page only, not counted in the page size)
        pub pinned: Vec<Channel>,
        /// Posts in this page
        pub posts: Vec<Channel>,
        /// First messages of the returned posts
        pub messages: Vec<super::Message>,
        /// Authors of the posts and first messages
        pub users: Vec<super::User>,
        /// Server members of those authors
        pub members: Vec<super::Member>,
        /// Cursor for the next page, if there is one
        #[serde(skip_serializing_if = "Option::is_none")]
        pub cursor: Option<String>,
        /// How many posts are hidden for inactivity
        pub hidden: u64,
        /// Number of replies (messages after the first) in each returned post
        #[serde(default)]
        pub replies: std::collections::HashMap<String, u64>,
    }

    /// Options when deleting a channel
    #[cfg_attr(feature = "rocket", derive(FromForm))]
    pub struct OptionsChannelDelete {
        /// Whether to not send a leave message
        pub leave_silently: Option<bool>,
    }

    /// Voice server token response
    pub struct CreateVoiceUserResponse {
        /// Token for authenticating with the voice server
        pub token: String,
        /// Url of the livekit server to connect to
        pub url: String,
    }

    /// Voice state for a channel
    pub struct ChannelVoiceState {
        pub id: String,
        /// The states of the users who are connected to the channel
        pub participants: Vec<UserVoiceState>,
    }

    /// Join a voice channel
    pub struct DataJoinCall {
        /// Name of the node to join
        pub node: Option<String>,
        /// Whether to force disconnect any other existing voice connections
        ///
        /// Useful for disconnecting on another device and joining on a new.
        pub force_disconnect: Option<bool>,
        /// Users which should be notified of the call starting
        ///
        /// Only used when the user is the first one connected.
        pub recipients: Option<Vec<String>>,
    }

    /// Change your own voice state in the call you are connected to
    pub struct DataEditVoiceState {
        /// Whether you can hear the call (false while you have deafened yourself)
        pub is_receiving: Option<bool>,
    }

    pub struct ChannelSlowmode {
        pub channel_id: String,
        pub duration: u64,
        pub retry_after: u64,
    }
);

impl Channel {
    /// Get a reference to this channel's id
    pub fn id(&self) -> &str {
        match self {
            Channel::DirectMessage { id, .. }
            | Channel::Group { id, .. }
            | Channel::SavedMessages { id, .. }
            | Channel::TextChannel { id, .. } => id,
        }
    }

    /// This returns a Result because the recipient name can't be determined here without a db call,
    /// which can't be done since this is models, which can't reference the database crate.
    ///
    /// If it returns None, you need to fetch the name from the db.
    pub fn name(&self) -> Option<&str> {
        match self {
            Channel::DirectMessage { .. } => None,
            Channel::SavedMessages { .. } => Some("Saved Messages"),
            Channel::TextChannel { name, .. } | Channel::Group { name, .. } => Some(name),
        }
    }
}
