use super::{AbstractChannels, PostQuery};
use crate::{
    util::ChunkedDatabaseGenerator, AbstractServers, Channel, FieldsChannel, IntoDocumentPath,
    MongoDb, PartialChannel,
};
use bson::{Bson, Document};
use futures::StreamExt;
use mongodb::options::ReadConcern;
use revolt_permissions::OverrideField;
use revolt_result::Result;

static COL: &str = "channels";

#[async_trait]
impl AbstractChannels for MongoDb {
    /// Insert a new channel in the database
    async fn insert_channel(&self, channel: &Channel) -> Result<()> {
        query!(self, insert_one, COL, &channel).map(|_| ())
    }

    /// Fetch a channel from the database
    async fn fetch_channel(&self, channel_id: &str) -> Result<Channel> {
        query!(self, find_one_by_id, COL, channel_id)?.ok_or_else(|| create_error!(NotFound))
    }

    /// Fetch all channels from the database
    async fn fetch_channels<'a>(&self, ids: &'a [String]) -> Result<Vec<Channel>> {
        Ok(self
            .col::<Channel>(COL)
            .find(doc! {
                "_id": {
                    "$in": ids
                }
            })
            .await
            .map_err(|_| create_database_error!("fetch", "channels"))?
            .filter_map(|s| async {
                if cfg!(debug_assertions) {
                    Some(s.unwrap())
                } else {
                    s.ok()
                }
            })
            .collect()
            .await)
    }

    /// Fetch all direct messages for a user
    async fn find_direct_messages(&self, user_id: &str) -> Result<Vec<Channel>> {
        query!(
            self,
            find,
            COL,
            doc! {
                "$or": [
                    {
                        "$or": [
                            {
                                "channel_type": "DirectMessage"
                            },
                            {
                                "channel_type": "Group"
                            }
                        ],
                        "recipients": user_id
                    },
                    {
                        "channel_type": "SavedMessages",
                        "user": user_id
                    }
                ]
            }
        )
    }

    // Fetch all group dms for a user
    async fn find_group_message_channels(
        &self,
        user_id: &str,
    ) -> Result<ChunkedDatabaseGenerator<Channel>> {
        let mut session = self
            .start_session()
            .await
            .map_err(|_| create_database_error!("start_session", COL))?;

        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .await
            .map_err(|_| create_database_error!("start_transaction", COL))?;

        let cursor = self
            .col(COL)
            .find(doc! {
                "channel_type": "Group",
                "recipients": user_id
            })
            .session(&mut session)
            .batch_size(100)
            .await
            .map_err(|_| create_database_error!("find", COL))?;

        Ok(ChunkedDatabaseGenerator::new_mongo(session, cursor))
    }

    // Fetch saved messages channel
    async fn find_saved_messages_channel(&self, user_id: &str) -> Result<Channel> {
        query!(
            self,
            find_one,
            COL,
            doc! {
                "channel_type": "SavedMessages",
                "user": user_id
            }
        )?
        .ok_or_else(|| create_error!(InternalError))
    }

    // Fetch direct message channel (DM or Saved Messages)
    async fn find_direct_message_channel(&self, user_a: &str, user_b: &str) -> Result<Channel> {
        let doc = match (user_a, user_b) {
            self_user if self_user.0 == self_user.1 => {
                doc! {
                    "channel_type": "SavedMessages",
                    "user": self_user.0
                }
            }
            users => {
                doc! {
                    "channel_type": "DirectMessage",
                    "recipients": {
                        "$all": [ users.0, users.1 ]
                    }
                }
            }
        };
        query!(self, find_one, COL, doc)?.ok_or_else(|| create_error!(NotFound))
    }

    /// Insert a user to a group
    async fn add_user_to_group(&self, channel: &str, user: &str) -> Result<()> {
        self.col::<Document>(COL)
            .update_one(
                doc! {
                    "_id": channel
                },
                doc! {
                    "$push": {
                        "recipients": user
                    }
                },
            )
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_one", "channel"))
    }

    /// Insert channel role permissions
    async fn set_channel_role_permission(
        &self,
        channel: &str,
        role: &str,
        permissions: OverrideField,
    ) -> Result<()> {
        self.col::<Document>(COL)
            .update_one(
                doc! { "_id": channel },
                doc! {
                "$set": {
                    "role_permissions.".to_owned() + role: permissions
                }
                },
            )
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_one", "channel"))
    }

    /// Set or remove one member's permission override
    async fn set_channel_user_permission(
        &self,
        channel: &str,
        user: &str,
        permissions: Option<OverrideField>,
    ) -> Result<()> {
        let path = "user_permissions.".to_owned() + user;
        let update = match permissions {
            Some(permissions) => doc! { "$set": { path: permissions } },
            None => doc! { "$unset": { path: 1_i32 } },
        };

        self.col::<Document>(COL)
            .update_one(doc! { "_id": channel }, update)
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_one", "channel"))
    }

    /// Remove a user's permission overrides from every channel of a server
    async fn remove_user_permissions_in_server(
        &self,
        server_id: &str,
        user_id: &str,
    ) -> Result<()> {
        let path = "user_permissions.".to_owned() + user_id;
        self.col::<Document>(COL)
            .update_many(
                doc! { "server": server_id, path.clone(): { "$exists": true } },
                doc! { "$unset": { path: 1_i32 } },
            )
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_many", "channel"))
    }

    // Update channel
    async fn update_channel(
        &self,
        id: &str,
        channel: &PartialChannel,
        remove: Vec<FieldsChannel>,
    ) -> Result<()> {
        query!(
            self,
            update_one_by_id,
            COL,
            id,
            channel,
            remove.iter().map(|x| x as &dyn IntoDocumentPath).collect(),
            None
        )
        .map(|_| ())
    }

    // Remove a user from a group
    async fn remove_user_from_group(&self, channel: &str, user: &str) -> Result<()> {
        self.col::<Document>(COL)
            .update_one(
                doc! {
                    "_id": channel
                },
                doc! {
                    "$pull": {
                        "recipients": user
                    }
                },
            )
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_one", "channels"))
    }

    // Remove a user from all specified groups
    async fn remove_user_from_groups(&self, channel_ids: Vec<String>, user_id: &str) -> Result<()> {
        self.col::<Document>(COL)
            .update_many(
                doc! {
                    "_id": { "$in": channel_ids },
                },
                doc! {
                    "$pull": {
                        "recipients": user_id
                    }
                },
            )
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_many", COL))
    }

    // Delete a channel
    async fn delete_channel(&self, channel: &Channel) -> Result<()> {
        let id = channel.id().to_string();
        let server_id = match channel {
            Channel::TextChannel { server, .. } => Some(server),
            _ => None,
        };

        // Delete invites and unreads.
        self.delete_associated_channel_objects(Bson::String(id.to_string()))
            .await?;

        // Delete messages.
        self.delete_bulk_messages(doc! {
            "channel": &id
        })
        .await?;

        // Remove from server object.
        if let Some(server) = server_id {
            let server = self.fetch_server(server).await?;
            let mut update = doc! {
                "$pull": {
                    "channels": &id
                }
            };

            if let Some(sys) = &server.system_messages {
                let mut unset = doc! {};

                if let Some(cid) = &sys.user_joined {
                    if &id == cid {
                        unset.insert("system_messages.user_joined", 1_i32);
                    }
                }

                if let Some(cid) = &sys.user_left {
                    if &id == cid {
                        unset.insert("system_messages.user_left", 1_i32);
                    }
                }

                if let Some(cid) = &sys.user_kicked {
                    if &id == cid {
                        unset.insert("system_messages.user_kicked", 1_i32);
                    }
                }

                if let Some(cid) = &sys.user_banned {
                    if &id == cid {
                        unset.insert("system_messages.user_banned", 1_i32);
                    }
                }

                if !unset.is_empty() {
                    update.insert("$unset", unset);
                }
            }

            // Rules channel used by the onboarding
            if server
                .onboarding
                .as_ref()
                .and_then(|onboarding| onboarding.rules_channel.as_ref())
                == Some(&id)
            {
                let unset = update.get_document_mut("$unset").ok();
                match unset {
                    Some(unset) => {
                        unset.insert("onboarding.rules_channel", 1_i32);
                    }
                    None => {
                        update.insert("$unset", doc! { "onboarding.rules_channel": 1_i32 });
                    }
                }
            }

            self.col::<Document>("servers")
                .update_one(
                    doc! {
                        "_id": server.id
                    },
                    update,
                )
                .await
                .map_err(|_| create_database_error!("update_one", "servers"))?;
        }

        // Delete associated attachments
        self.delete_many_attachments(doc! {
            "used_for.id": &id
        })
        .await?;

        // Delete the channel itself
        query!(self, delete_one_by_id, COL, channel.id()).map(|_| ())
    }

    async fn fetch_last_message(&self, channel_id: &str) -> Result<Option<String>> {
        self.col::<Document>("messages")
            .find_one(doc! {"channel": channel_id})
            .sort(doc! {"_id": -1})
            .projection(doc! {"_id": 1})
            .await
            .map(|doc| doc.map(|d| String::from(d.get_str("_id").expect("failed to get _id"))))
            .map_err(|_| create_database_error!("find_one", "messages"))
    }

    async fn update_last_messsage_id(
        &self,
        channel_id: &str,
        message_id: Option<&str>,
    ) -> Result<()> {
        if let Some(message_id) = message_id {
            self.col::<Document>(COL)
                .update_one(
                    doc! {"_id": channel_id},
                    doc! {"$set": {"last_message_id": message_id}},
                )
                .await
                .map(|_| ())
                .map_err(|_| create_database_error!("update_one", "channels"))
        } else {
            self.col::<Document>(COL)
                .update_one(
                    doc! {"_id": channel_id},
                    doc! {"$unset": {"last_message_id": ""}},
                )
                .await
                .map(|_| ())
                .map_err(|_| create_database_error!("update_one", "channels"))
        }
    }
    async fn fetch_posts(&self, query: &PostQuery) -> Result<Vec<Channel>> {
        let key = if query.sort_created { "_id" } else { "last_message_id" };
        let mut filter = doc! {
            "post.forum": &query.forum,
            "post.pinned": { "$ne": true },
            "post.first_message": { "$exists": true },
        };
        if let Some(tag) = &query.tag {
            filter.insert("post.tags", tag);
        }
        if let Some(title) = &query.title {
            filter.insert(
                "post.title",
                doc! { "$regex": regex::escape(title), "$options": "i" },
            );
        }
        let mut activity = Document::new();
        if let Some(threshold) = &query.hidden_before {
            activity.insert(if query.hidden { "$lt" } else { "$gte" }, threshold);
        }
        if !query.sort_created {
            if let Some(before) = &query.before {
                // with $gte also set, both bounds apply
                activity.insert("$lt", before);
            }
        } else if let Some(before) = &query.before {
            filter.insert("_id", doc! { "$lt": before });
        }
        if !activity.is_empty() {
            filter.insert("last_message_id", activity);
        }

        Ok(self
            .col::<Channel>(COL)
            .find(filter)
            .sort(doc! { key: -1_i32 })
            .limit(query.limit)
            .await
            .map_err(|_| create_database_error!("find", "channels"))?
            .filter_map(|s| async { s.ok() })
            .collect()
            .await)
    }

    async fn fetch_pinned_posts(&self, forum_id: &str) -> Result<Vec<Channel>> {
        Ok(self
            .col::<Channel>(COL)
            .find(doc! { "post.forum": forum_id, "post.pinned": true })
            .sort(doc! { "_id": -1_i32 })
            .await
            .map_err(|_| create_database_error!("find", "channels"))?
            .filter_map(|s| async { s.ok() })
            .collect()
            .await)
    }

    async fn count_hidden_posts(&self, forum_id: &str, before: &str) -> Result<u64> {
        self.col::<Document>(COL)
            .count_documents(doc! {
                "post.forum": forum_id,
                "post.pinned": { "$ne": true },
                "post.first_message": { "$exists": true },
                "last_message_id": { "$lt": before },
            })
            .await
            .map_err(|_| create_database_error!("count_documents", "channels"))
    }

    async fn fetch_all_posts(&self, forum_id: &str) -> Result<Vec<Channel>> {
        Ok(self
            .col::<Channel>(COL)
            .find(doc! { "post.forum": forum_id })
            .await
            .map_err(|_| create_database_error!("find", "channels"))?
            .filter_map(|s| async { s.ok() })
            .collect()
            .await)
    }

    async fn set_post_first_message(&self, post_id: &str, message_id: &str) -> Result<bool> {
        self.col::<Document>(COL)
            .update_one(
                doc! { "_id": post_id, "post": { "$exists": true }, "post.first_message": { "$exists": false } },
                doc! { "$set": { "post.first_message": message_id } },
            )
            .await
            .map(|result| result.modified_count > 0)
            .map_err(|_| create_database_error!("update_one", "channels"))
    }

    async fn count_post_messages(
        &self,
        post_ids: &[String],
    ) -> Result<std::collections::HashMap<String, u64>> {
        #[derive(serde::Deserialize)]
        struct Count {
            #[serde(rename = "_id")]
            channel: String,
            n: i64,
        }

        let mut cursor = self
            .col::<Document>("messages")
            .aggregate(vec![
                doc! { "$match": { "channel": { "$in": post_ids } } },
                doc! { "$group": { "_id": "$channel", "n": { "$sum": 1 } } },
            ])
            .await
            .map_err(|_| create_database_error!("aggregate", "messages"))?
            .with_type::<Count>();

        let mut counts = std::collections::HashMap::new();
        while let Some(Ok(item)) = cursor.next().await {
            counts.insert(item.channel, item.n.max(0) as u64);
        }
        Ok(counts)
    }
}

impl MongoDb {
    pub async fn delete_associated_channel_objects(&self, id: Bson) -> Result<()> {
        // Delete all invites to these channels.
        self.col::<Document>("channel_invites")
            .delete_many(doc! {
                "channel": &id
            })
            .await
            .map_err(|_| create_database_error!("delete_many", "channel_invites"))?;

        // Delete unread message objects on channels.
        self.col::<Document>("channel_unreads")
            .delete_many(doc! {
                "_id.channel": &id
            })
            .await
            .map_err(|_| create_database_error!("delete_many", "channel_unreads"))
            .map(|_| ())?;

        // update many attachments with parent id

        // Delete all webhooks on this channel.
        self.col::<Document>("webhooks")
            .delete_many(doc! {
                "channel": &id
            })
            .await
            .map_err(|_| create_database_error!("delete_many", "webhooks"))
            .map(|_| ())
    }

}
