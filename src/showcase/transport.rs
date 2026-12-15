//! In-process `tdlib::Transport` serving realistic synthetic TDLib updates and RPC
//! responses to the real `telegram-adwaita` model & GTK 4 UI widgets.

use std::collections::{HashSet, VecDeque};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::assets::*;
use super::fixtures::*;

struct TransportState {
    dataset: ShowcaseDataset,
    next_client_id: i32,
    started_clients: HashSet<i32>,
    loaded_lists: HashSet<(i32, String)>,
    outbox: VecDeque<String>,
    closed: bool,
}

/// Thread-safe in-process mock TDLib engine implementing `tdlib::Transport`.
pub(super) struct ShowcaseTransport {
    state: Mutex<TransportState>,
    cv: Condvar,
}

impl ShowcaseTransport {
    pub(super) fn new(dataset: ShowcaseDataset) -> Self {
        Self {
            state: Mutex::new(TransportState {
                dataset,
                next_client_id: 1,
                started_clients: HashSet::new(),
                loaded_lists: HashSet::new(),
                outbox: VecDeque::new(),
                closed: false,
            }),
            cv: Condvar::new(),
        }
    }

    /// Signals any blocked `receive()` call to wake up cleanly on shutdown.
    pub(super) fn shutdown(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            self.cv.notify_all();
        }
    }
}

impl tdlib::Transport for ShowcaseTransport {
    fn create_client(&self) -> i32 {
        let mut state = match self.state.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        let id = state.next_client_id;
        state.next_client_id += 1;
        id
    }

    fn send(&self, client_id: i32, request: String) {
        let Ok(req) = serde_json::from_str::<Value>(&request) else {
            return;
        };
        let req_type = req["@type"].as_str().unwrap_or_default().to_owned();
        let extra = req.get("@extra").cloned();

        let mut state = match self.state.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };

        // Like real TDLib, emit WaitTdlibParameters on the very first request for a client.
        if state.started_clients.insert(client_id) {
            state.push_update(
                client_id,
                json!({
                    "@type": "updateAuthorizationState",
                    "authorization_state": { "@type": "authorizationStateWaitTdlibParameters" }
                }),
            );
        }

        state.handle_request(client_id, &req_type, &req, extra.as_ref());
        self.cv.notify_all();
    }

    fn receive(&self, timeout: f64) -> Option<String> {
        let mut state = match self.state.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        let wait = Duration::from_secs_f64(timeout.clamp(0.01, 0.25));
        let deadline = Instant::now() + wait;
        loop {
            if let Some(msg) = state.outbox.pop_front() {
                return Some(msg);
            }
            if state.closed {
                return None;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (guard, timeout_res) = match self.cv.wait_timeout(state, remaining) {
                Ok(res) => res,
                Err(e) => e.into_inner(),
            };
            state = guard;
            if timeout_res.timed_out() {
                return state.outbox.pop_front();
            }
        }
    }
}

impl TransportState {
    fn push_raw(&mut self, client_id: i32, mut obj: Value, extra: Option<&Value>) {
        obj["@client_id"] = json!(client_id);
        if let Some(extra) = extra {
            obj["@extra"] = extra.clone();
        }
        self.outbox.push_back(obj.to_string());
    }

    fn push_update(&mut self, client_id: i32, update: Value) {
        self.push_raw(client_id, update, None);
    }

    fn push_ok(&mut self, client_id: i32, extra: Option<&Value>) {
        self.push_raw(client_id, json!({ "@type": "ok" }), extra);
    }

    fn push_error(&mut self, client_id: i32, extra: Option<&Value>, code: i32, message: &str) {
        self.push_raw(
            client_id,
            json!({ "@type": "error", "code": code, "message": message }),
            extra,
        );
    }

    fn emit_initial_session_state(&mut self, client_id: i32) {
        // Users first so every chat & message resolves immediately
        let users: Vec<Value> = self.dataset.users.values().cloned().collect();
        for user in users {
            self.push_update(client_id, json!({ "@type": "updateUser", "user": user }));
        }

        // Supergroups & channels
        let sgs: Vec<Value> = self.dataset.supergroups.values().cloned().collect();
        for sg in sgs {
            self.push_update(
                client_id,
                json!({ "@type": "updateSupergroup", "supergroup": sg }),
            );
        }

        // Chat folders bar (All Chats + Work, Friends, Channels, Bots)
        let folder_infos: Vec<Value> = self
            .dataset
            .folders
            .iter()
            .map(|f| {
                json!({
                    "@type": "chatFolderInfo",
                    "id": f.id,
                    "name": {
                        "@type": "chatFolderName",
                        "text": { "@type": "formattedText", "text": f.title, "entities": [] },
                        "animate_custom_emoji": true
                    },
                    "icon": { "@type": "chatFolderIcon", "name": f.icon },
                    "color_id": -1
                })
            })
            .collect();
        self.push_update(
            client_id,
            json!({
                "@type": "updateChatFolders",
                "chat_folders": folder_infos,
                "main_chat_list_position": 0,
                "are_tags_enabled": false
            }),
        );

        // Folder unread badges
        let folder_counts: Vec<(i32, i32, i32, i32)> = self
            .dataset
            .folders
            .iter()
            .map(|f| (f.id, f.chat_ids.len() as i32, f.unread_chats, f.unread_unmuted_chats))
            .collect();
        for (fid, total, unread, unread_unmuted) in folder_counts {
            self.push_update(
                client_id,
                json!({
                    "@type": "updateUnreadChatCount",
                    "chat_list": { "@type": "chatListFolder", "chat_folder_id": fid },
                    "total_count": total,
                    "unread_count": unread,
                    "unread_unmuted_count": unread_unmuted
                }),
            );
        }
        self.push_update(
            client_id,
            json!({
                "@type": "updateUnreadChatCount",
                "chat_list": { "@type": "chatListMain" },
                "total_count": self.dataset.chats.len(),
                "unread_count": 4,
                "unread_unmuted_count": 3
            }),
        );

        // Emit chats & positions
        let chats = self.dataset.chats.clone();
        for entry in chats {
            self.push_update(
                client_id,
                json!({ "@type": "updateNewChat", "chat": entry.chat_json }),
            );
            for pos in entry.positions {
                self.push_update(
                    client_id,
                    json!({
                        "@type": "updateChatPosition",
                        "chat_id": entry.chat_id,
                        "position": pos
                    }),
                );
            }
        }
    }

    fn handle_request(
        &mut self,
        client_id: i32,
        req_type: &str,
        req: &Value,
        extra: Option<&Value>,
    ) {
        match req_type {
            "setLogVerbosityLevel" | "setOption" | "openChat" | "closeChat" | "viewMessages"
            | "sendChatAction" | "setChatDraftMessage" | "closeWebApp" => {
                self.push_ok(client_id, extra);
            }
            "close" => {
                self.push_ok(client_id, extra);
                self.push_update(
                    client_id,
                    json!({
                        "@type": "updateAuthorizationState",
                        "authorization_state": { "@type": "authorizationStateClosed" }
                    }),
                );
            }
            "setTdlibParameters" => {
                self.push_ok(client_id, extra);
                self.emit_initial_session_state(client_id);
                self.push_update(
                    client_id,
                    json!({
                        "@type": "updateAuthorizationState",
                        "authorization_state": { "@type": "authorizationStateReady" }
                    }),
                );
            }
            "getMe" => {
                if let Some(me) = self.dataset.users.get(&USER_ME).cloned() {
                    self.push_raw(client_id, me, extra);
                } else {
                    self.push_error(client_id, extra, 404, "Not Found");
                }
            }
            "loadChats" => {
                let list_key = req["chat_list"].to_string();
                if self.loaded_lists.insert((client_id, list_key)) {
                    self.push_ok(client_id, extra);
                } else {
                    // TDLib returns 404 when all chats in the list have been loaded
                    self.push_error(client_id, extra, 404, "Not Found");
                }
            }
            "getChatFolder" => {
                let fid = req["chat_folder_id"].as_i64().unwrap_or_default() as i32;
                if let Some(folder) = self.dataset.folders.iter().find(|f| f.id == fid).cloned() {
                    self.push_raw(
                        client_id,
                        json!({
                            "@type": "chatFolder",
                            "name": {
                                "@type": "chatFolderName",
                                "text": { "@type": "formattedText", "text": folder.title, "entities": [] },
                                "animate_custom_emoji": true
                            },
                            "icon": { "@type": "chatFolderIcon", "name": folder.icon },
                            "included_chat_ids": folder.chat_ids
                        }),
                        extra,
                    );
                } else {
                    self.push_error(client_id, extra, 404, "Not Found");
                }
            }
            "getChat" => {
                let cid = req["chat_id"].as_i64().unwrap_or_default();
                if let Some(&idx) = self.dataset.chat_by_id.get(&cid) {
                    let chat = self.dataset.chats[idx].chat_json.clone();
                    self.push_raw(client_id, chat, extra);
                } else {
                    self.push_error(client_id, extra, 404, "Not Found");
                }
            }
            "getChatHistory" | "getForumTopicHistory" => {
                let chat_id = req["chat_id"].as_i64().unwrap_or_default();
                let from_id = req["from_message_id"].as_i64().unwrap_or_default();
                let limit = req["limit"].as_i64().unwrap_or(40).max(0) as usize;
                let messages = self.chat_history_slice(chat_id, from_id, limit);
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "messages",
                        "total_count": messages.len(),
                        "messages": messages
                    }),
                    extra,
                );
            }
            "getMessage" => {
                let chat_id = req["chat_id"].as_i64().unwrap_or_default();
                let msg_id = req["message_id"].as_i64().unwrap_or_default();
                let found = self
                    .dataset
                    .chat_by_id
                    .get(&chat_id)
                    .and_then(|&idx| {
                        self.dataset.chats[idx]
                            .messages
                            .iter()
                            .find(|m| m["id"].as_i64() == Some(msg_id))
                            .cloned()
                    });
                match found {
                    Some(msg) => self.push_raw(client_id, msg, extra),
                    None => self.push_error(client_id, extra, 404, "Not Found"),
                }
            }
            "getMessageProperties" => {
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "messageProperties",
                        "can_be_copied": true,
                        "can_be_deleted_only_for_self": true,
                        "can_be_deleted_for_all_users": true,
                        "can_be_edited": true,
                        "can_be_forwarded": true,
                        "can_be_pinned": true,
                        "can_be_replied": true,
                        "can_be_saved": true,
                        "can_get_link": true
                    }),
                    extra,
                );
            }
            "getForumTopics" => {
                let chat_id = req["chat_id"].as_i64().unwrap_or_default();
                let topics = self
                    .dataset
                    .forum_topics
                    .get(&chat_id)
                    .cloned()
                    .unwrap_or_default();
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "forumTopics",
                        "total_count": topics.len(),
                        "topics": topics,
                        "next_offset_date": 0,
                        "next_offset_message_id": 0,
                        "next_offset_forum_topic_id": 0
                    }),
                    extra,
                );
            }
            "searchChatMessages" => {
                let chat_id = req["chat_id"].as_i64().unwrap_or_default();
                let filter_type = req["filter"]["@type"].as_str().unwrap_or_default();
                let found = self.search_chat_messages(chat_id, filter_type);
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "foundChatMessages",
                        "total_count": found.len(),
                        "messages": found,
                        "next_from_message_id": 0
                    }),
                    extra,
                );
            }
            "getUser" => {
                let uid = req["user_id"].as_i64().unwrap_or_default();
                match self.dataset.users.get(&uid).cloned() {
                    Some(u) => self.push_raw(client_id, u, extra),
                    None => self.push_error(client_id, extra, 404, "Not Found"),
                }
            }
            "getUserFullInfo" => {
                let uid = req["user_id"].as_i64().unwrap_or_default();
                let info = self
                    .dataset
                    .user_full_infos
                    .get(&uid)
                    .cloned()
                    .unwrap_or_else(|| json!({ "@type": "userFullInfo", "group_in_common_count": 1 }));
                self.push_raw(client_id, info, extra);
            }
            "getSupergroup" => {
                let sg_id = req["supergroup_id"].as_i64().unwrap_or_default();
                match self.dataset.supergroups.get(&sg_id).cloned() {
                    Some(sg) => self.push_raw(client_id, sg, extra),
                    None => self.push_error(client_id, extra, 404, "Not Found"),
                }
            }
            "getSupergroupFullInfo" => {
                let sg_id = req["supergroup_id"].as_i64().unwrap_or_default();
                let info = self
                    .dataset
                    .supergroup_full_infos
                    .get(&sg_id)
                    .cloned()
                    .unwrap_or_else(|| json!({ "@type": "supergroupFullInfo", "member_count": 42 }));
                self.push_raw(client_id, info, extra);
            }
            "getSupergroupMembers" => {
                let now = self.dataset.now;
                let members = vec![
                    json!({
                        "@type": "chatMember",
                        "member_id": { "@type": "messageSenderUser", "user_id": USER_ME },
                        "joined_chat_date": now - 86_400 * 120,
                        "status": { "@type": "chatMemberStatusCreator", "custom_title": "Founder", "is_member": true }
                    }),
                    json!({
                        "@type": "chatMember",
                        "member_id": { "@type": "messageSenderUser", "user_id": USER_ELENA },
                        "joined_chat_date": now - 86_400 * 95,
                        "status": { "@type": "chatMemberStatusAdministrator", "custom_title": "Design Lead", "can_be_edited": false }
                    }),
                    json!({
                        "@type": "chatMember",
                        "member_id": { "@type": "messageSenderUser", "user_id": USER_MARCUS },
                        "joined_chat_date": now - 86_400 * 60,
                        "status": { "@type": "chatMemberStatusMember", "member_until_date": 0 }
                    }),
                    json!({
                        "@type": "chatMember",
                        "member_id": { "@type": "messageSenderUser", "user_id": USER_SOPHIE },
                        "joined_chat_date": now - 86_400 * 40,
                        "status": { "@type": "chatMemberStatusMember", "member_until_date": 0 }
                    }),
                    json!({
                        "@type": "chatMember",
                        "member_id": { "@type": "messageSenderUser", "user_id": USER_DANIEL },
                        "joined_chat_date": now - 86_400 * 18,
                        "status": { "@type": "chatMemberStatusMember", "member_until_date": 0 }
                    }),
                ];
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "chatMembers",
                        "total_count": members.len(),
                        "members": members
                    }),
                    extra,
                );
            }
            "downloadFile" => {
                let file_id = req["file_id"].as_i64().unwrap_or_default() as i32;
                let file = make_file_obj(file_id, &self.dataset.assets);
                self.push_raw(client_id, file.clone(), extra);
                self.push_update(client_id, json!({ "@type": "updateFile", "file": file }));
            }
            "searchPublicChat" => {
                let username = req["username"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches('@')
                    .to_ascii_lowercase();
                if username == "gif" || username == "travelbuddybot" {
                    let bot_uid = if username == "gif" {
                        USER_GIF_BOT
                    } else {
                        USER_TRAVEL_BOT
                    };
                    if let Some(u) = self.dataset.users.get(&bot_uid).cloned() {
                        self.push_update(client_id, json!({ "@type": "updateUser", "user": u }));
                    }
                    let chat = json!({
                        "@type": "chat",
                        "id": bot_uid,
                        "type": { "@type": "chatTypePrivate", "user_id": bot_uid },
                        "title": if bot_uid == USER_GIF_BOT { "GIF Search" } else { "TravelBuddy" },
                        "permissions": { "@type": "chatPermissions", "can_send_basic_messages": true },
                        "notification_settings": { "@type": "chatNotificationSettings", "use_default_mute_for": true },
                        "available_reactions": { "@type": "chatAvailableReactionsAll", "max_reaction_count": 11 }
                    });
                    self.push_update(client_id, json!({ "@type": "updateNewChat", "chat": chat }));
                    self.push_raw(client_id, chat, extra);
                } else {
                    self.push_error(client_id, extra, 404, "Username not found");
                }
            }
            "getInlineQueryResults" => {
                let results = self.dataset.inline_results_json();
                self.push_raw(client_id, results, extra);
            }
            "getInstalledStickerSets" => {
                let is_custom =
                    req["sticker_type"]["@type"].as_str() == Some("stickerTypeCustomEmoji");
                let sets = if is_custom {
                    vec![]
                } else {
                    vec![self.dataset.sticker_set_info_json()]
                };
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "stickerSets",
                        "total_count": sets.len(),
                        "sets": sets
                    }),
                    extra,
                );
            }
            "getTrendingStickerSets" => {
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "trendingStickerSets",
                        "total_count": 0,
                        "sets": [],
                        "is_premium": false
                    }),
                    extra,
                );
            }
            "getStickerSet" => {
                let set = self.dataset.sticker_set_json();
                self.push_raw(client_id, set, extra);
            }
            "getFavoriteStickers" | "getRecentStickers" => {
                let stickers = vec![
                    make_tgs_sticker(9001, STICKER_SET_ID, "⭐", FILE_STICKER_STARS, &self.dataset.assets),
                    make_tgs_sticker(9002, STICKER_SET_ID, "🎁", FILE_STICKER_GIFT, &self.dataset.assets),
                    make_tgs_sticker(9003, STICKER_SET_ID, "✨", FILE_STICKER_SENT, &self.dataset.assets),
                    make_tgs_sticker(9004, STICKER_SET_ID, "🧭", FILE_STICKER_COMPASS, &self.dataset.assets),
                    make_tgs_sticker(9005, STICKER_SET_ID, "🎙", FILE_STICKER_SPARKLE, &self.dataset.assets),
                ];
                self.push_raw(
                    client_id,
                    json!({ "@type": "stickers", "stickers": stickers }),
                    extra,
                );
            }
            "getSavedAnimations" => {
                self.push_raw(client_id, json!({ "@type": "animations", "animations": [] }), extra);
            }
            "getEmojiCategories" => {
                let categories = vec![
                    json!({
                        "@type": "emojiCategory",
                        "name": "Love",
                        "icon": make_tgs_sticker(9101, STICKER_SET_ID, "❤️", FILE_STICKER_GIFT, &self.dataset.assets),
                        "source": { "@type": "emojiCategorySourceSearch", "emojis": ["❤️", "😍", "🥰", "😘", "🔥"] }
                    }),
                    json!({
                        "@type": "emojiCategory",
                        "name": "Celebrate",
                        "icon": make_tgs_sticker(9102, STICKER_SET_ID, "🎉", FILE_STICKER_STARS, &self.dataset.assets),
                        "source": { "@type": "emojiCategorySourceSearch", "emojis": ["🎉", "✨", "⭐", "👏", "🙌"] }
                    }),
                    json!({
                        "@type": "emojiCategory",
                        "name": "Travel",
                        "icon": make_tgs_sticker(9103, STICKER_SET_ID, "🧭", FILE_STICKER_COMPASS, &self.dataset.assets),
                        "source": { "@type": "emojiCategorySourceSearch", "emojis": ["✈️", "🏔️", "☕", "🧭", "🌅"] }
                    }),
                ];
                self.push_raw(
                    client_id,
                    json!({ "@type": "emojiCategories", "categories": categories }),
                    extra,
                );
            }
            "getCustomEmojiStickers" => {
                self.push_raw(client_id, json!({ "@type": "stickers", "stickers": [] }), extra);
            }
            "getEmojiReaction" => {
                // Returning 404 lets `MessageReactionsBar` render crisp bundled Apple Color Emoji
                // glyphs directly instead of substituting placeholder sticker artwork.
                self.push_error(client_id, extra, 404, "Not Found");
            }
            "getMessageAvailableReactions" => {
                let list = ["👍", "❤️", "🔥", "🎉", "👏", "😍", "🤔"];
                let items: Vec<Value> = list
                    .iter()
                    .map(|e| {
                        json!({
                            "@type": "availableReaction",
                            "type": { "@type": "reactionTypeEmoji", "emoji": e },
                            "needs_premium": false
                        })
                    })
                    .collect();
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "availableReactions",
                        "top_reactions": items,
                        "recent_reactions": [],
                        "popular_reactions": items,
                        "allow_custom_emoji": false,
                        "are_tags": false
                    }),
                    extra,
                );
            }
            "getChatSponsoredMessages" => {
                self.push_raw(
                    client_id,
                    json!({ "@type": "sponsoredMessages", "messages": [] }),
                    extra,
                );
            }
            "getAttachmentMenuBot" => {
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "attachmentMenuBot",
                        "bot_user_id": USER_TRAVEL_BOT,
                        "supports_self_chat": true,
                        "supports_user_chats": true,
                        "supports_bot_chats": true,
                        "is_added": true,
                        "name": "Brew & Roast"
                    }),
                    extra,
                );
            }
            "openWebApp" => {
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "webAppInfo",
                        "launch_id": "777",
                        "url": self.dataset.mini_app_url
                    }),
                    extra,
                );
            }
            "getOption" => {
                self.push_raw(client_id, json!({ "@type": "optionValueEmpty" }), extra);
            }
            "getActiveSessions" => {
                let now = self.dataset.now;
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "sessions",
                        "sessions": [
                            {
                                "@type": "session",
                                "id": "1",
                                "is_current": true,
                                "is_password_pending": false,
                                "application_name": "Telegram Adwaita",
                                "application_version": "0.1.0",
                                "device_model": "ThinkPad X1 Carbon",
                                "platform": "Linux",
                                "system_version": "Fedora Workstation",
                                "log_in_date": now - 86_400 * 14,
                                "last_active_date": now,
                                "country": "United States",
                                "location": "San Francisco, CA"
                            }
                        ],
                        "inactive_session_ttl_days": 180
                    }),
                    extra,
                );
            }
            "getStorageStatistics" => {
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "storageStatistics",
                        "size": 148_200_000,
                        "count": 312,
                        "by_chat": []
                    }),
                    extra,
                );
            }
            "getProxies" => {
                self.push_raw(client_id, json!({ "@type": "proxies", "proxies": [] }), extra);
            }
            "getPasswordState" => {
                self.push_raw(
                    client_id,
                    json!({
                        "@type": "passwordState",
                        "has_password": true,
                        "password_hint": "Favorite roast",
                        "has_recovery_email_address": true
                    }),
                    extra,
                );
            }
            _ => {
                self.push_error(
                    client_id,
                    extra,
                    400,
                    &format!("showcase transport: unsupported {req_type}"),
                );
            }
        }
    }

    fn chat_history_slice(&self, chat_id: i64, from_message_id: i64, limit: usize) -> Vec<Value> {
        let Some(&idx) = self.dataset.chat_by_id.get(&chat_id) else {
            return Vec::new();
        };
        // TDLib returns newest-first strictly older than `from_message_id` (when `from_message_id > 0`).
        self.dataset.chats[idx]
            .messages
            .iter()
            .rev()
            .filter(|m| {
                let id = m["id"].as_i64().unwrap_or_default();
                from_message_id == 0 || id < from_message_id
            })
            .take(limit)
            .cloned()
            .collect()
    }

    fn search_chat_messages(&self, chat_id: i64, filter_type: &str) -> Vec<Value> {
        match filter_type {
            "searchMessagesFilterPinned" => self
                .dataset
                .pinned_messages
                .get(&chat_id)
                .cloned()
                .unwrap_or_default(),
            "searchMessagesFilterPhotoAndVideo" | "searchMessagesFilterPhoto" => {
                // Populate ChatInfoWindow's Shared Media grid with 6 realistic photos!
                let gallery = [
                    (9506, FILE_PHOTO_ALPINE, "Alpine golden hour"),
                    (9505, FILE_PHOTO_LIGHTHOUSE, "Lighthouse headland"),
                    (9504, FILE_PHOTO_WORKSPACE, "Desk setup"),
                    (9503, FILE_PHOTO_LISBON, "Lisbon Tram 28"),
                    (9502, FILE_PHOTO_COFFEE, "Brew & Roast"),
                    (9501, FILE_PHOTO_AURORA, "Arctic fjord aurora"),
                ];
                let now = self.dataset.now;
                gallery
                    .iter()
                    .enumerate()
                    .map(|(i, &(id, fid, caption))| {
                        json!({
                            "@type": "message",
                            "id": id,
                            "sender_id": { "@type": "messageSenderUser", "user_id": USER_ELENA },
                            "chat_id": chat_id,
                            "is_outgoing": false,
                            "can_be_saved": true,
                            "date": now - (i as i32 + 1) * 3600,
                            "content": {
                                "@type": "messagePhoto",
                                "photo": make_photo_obj(fid, &self.dataset.assets),
                                "caption": { "@type": "formattedText", "text": caption, "entities": [] }
                            }
                        })
                    })
                    .collect()
            }
            "searchMessagesFilterDocument" => self
                .dataset
                .chat_by_id
                .get(&CHAT_ELENA)
                .map(|&idx| {
                    self.dataset.chats[idx]
                        .messages
                        .iter()
                        .filter(|m| m["content"]["@type"].as_str() == Some("messageDocument"))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdlib::Transport;

    #[test]
    fn showcase_dataset_deserializes_to_tdlib_types() {
        let tmp = temp_dir::TempDir::with_prefix("tg-showcase-test").unwrap();
        let assets = ShowcaseAssets::generate(tmp.path()).unwrap();
        let ds = ShowcaseDataset::build(assets, "http://127.0.0.1:9999/app".into());

        for user in ds.users.values() {
            let parsed: Result<tdlib::types::User, _> = serde_json::from_value(user.clone());
            assert!(parsed.is_ok(), "user failed: {parsed:?}\n{user}");
        }
        for sg in ds.supergroups.values() {
            let parsed: Result<tdlib::types::Supergroup, _> = serde_json::from_value(sg.clone());
            assert!(parsed.is_ok(), "supergroup failed: {parsed:?}\n{sg}");
        }
        for entry in &ds.chats {
            let parsed: Result<tdlib::types::Chat, _> =
                serde_json::from_value(entry.chat_json.clone());
            assert!(parsed.is_ok(), "chat failed: {parsed:?}\n{}", entry.chat_json);
            for msg in &entry.messages {
                let parsed: Result<tdlib::types::Message, _> =
                    serde_json::from_value(msg.clone());
                assert!(parsed.is_ok(), "msg failed: {parsed:?}\n{msg}");
            }
        }
        let inline: Result<tdlib::types::InlineQueryResults, _> =
            serde_json::from_value(ds.inline_results_json());
        assert!(inline.is_ok(), "inline results failed: {inline:?}");

        let set: Result<tdlib::types::StickerSet, _> =
            serde_json::from_value(ds.sticker_set_json());
        assert!(set.is_ok(), "sticker set failed: {set:?}");
    }

    #[test]
    fn transport_handles_auth_and_history_roundtrip() {
        let tmp = temp_dir::TempDir::with_prefix("tg-showcase-tx").unwrap();
        let assets = ShowcaseAssets::generate(tmp.path()).unwrap();
        let ds = ShowcaseDataset::build(assets, "http://127.0.0.1:9999/app".into());
        let transport = ShowcaseTransport::new(ds);
        let cid = transport.create_client();
        transport.send(
            cid,
            r#"{"@type":"setTdlibParameters","@extra":1,"database_directory":"/tmp/db"}"#.into(),
        );
        let mut saw_ready = false;
        while let Some(raw) = transport.receive(0.02) {
            let v: Value = serde_json::from_str(&raw).unwrap();
            if v["@type"] == "updateAuthorizationState"
                && v["authorization_state"]["@type"] == "authorizationStateReady"
            {
                saw_ready = true;
            }
            if v.get("@extra").is_none() {
                let parsed: Result<tdlib::enums::Update, _> = serde_json::from_value(v.clone());
                assert!(parsed.is_ok(), "invalid update: {parsed:?}\n{v}");
            }
        }
        assert!(saw_ready, "expected authorizationStateReady");
    }
}
