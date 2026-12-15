//! Realistic Telegram dataset (users, folders, forum supergroup, private chats,
//! channels, bots, messages, albums, polls, voice notes, TGS stickers, and inline results)
//! serialized in authentic TDLib JSON format for the in-process showcase transport.

use std::collections::HashMap;

use gtk::glib;
use serde_json::{json, Value};

use super::assets::*;
use crate::services::voice_recorder;

// Well-known entity IDs referenced by `scenes.rs` and `transport.rs`.
pub(super) const USER_ME: i64 = 1001;
pub(super) const USER_ELENA: i64 = 1002;
pub(super) const USER_MARCUS: i64 = 1003;
pub(super) const USER_SOPHIE: i64 = 1004;
pub(super) const USER_DANIEL: i64 = 1005;
pub(super) const USER_TRAVEL_BOT: i64 = 2001;
pub(super) const USER_GIF_BOT: i64 = 2002;

pub(super) const SG_DESIGN: i64 = 3001;
pub(super) const SG_GNOME_NEWS: i64 = 3002;
pub(super) const SG_LISBON_TRIP: i64 = 3003;
pub(super) const SG_RUST_SYSTEMS: i64 = 3004;

pub(super) const CHAT_DESIGN: i64 = -1_000_000_003_001;
pub(super) const CHAT_ELENA: i64 = USER_ELENA;
pub(super) const CHAT_SAVED: i64 = USER_ME;
pub(super) const CHAT_TRAVEL_BOT: i64 = USER_TRAVEL_BOT;
pub(super) const CHAT_GNOME_NEWS: i64 = -1_000_000_003_002;
pub(super) const CHAT_MARCUS: i64 = USER_MARCUS;
pub(super) const CHAT_LISBON_TRIP: i64 = -1_000_000_003_003;
pub(super) const CHAT_DANIEL: i64 = USER_DANIEL;
pub(super) const CHAT_RUST_SYSTEMS: i64 = -1_000_000_003_004;

// Key message IDs used by scenes (e.g. MediaPlayerBar sync, Multi-Select, TGS chat)
pub(super) const MSG_DESIGN_VOICE: i64 = 107;
pub(super) const MSG_ELENA_SELECT_IDS: [i64; 3] = [202, 203, 204];

pub(super) const FOLDER_WORK: i32 = 2;
pub(super) const FOLDER_FRIENDS: i32 = 3;
pub(super) const FOLDER_CHANNELS: i32 = 4;
pub(super) const FOLDER_BOTS: i32 = 5;

pub(super) const STICKER_SET_ID: i64 = 770_001;

#[derive(Clone)]
pub(super) struct ShowcaseDataset {
    pub(super) now: i32,
    pub(super) assets: ShowcaseAssets,
    pub(super) mini_app_url: String,
    pub(super) users: HashMap<i64, Value>,
    pub(super) user_full_infos: HashMap<i64, Value>,
    pub(super) supergroups: HashMap<i64, Value>,
    pub(super) supergroup_full_infos: HashMap<i64, Value>,
    pub(super) chats: Vec<ChatEntry>,
    pub(super) chat_by_id: HashMap<i64, usize>,
    pub(super) folders: Vec<FolderEntry>,
    pub(super) forum_topics: HashMap<i64, Vec<Value>>,
    pub(super) pinned_messages: HashMap<i64, Vec<Value>>,
}

#[derive(Clone)]
pub(super) struct ChatEntry {
    pub(super) chat_id: i64,
    pub(super) chat_json: Value,
    pub(super) positions: Vec<Value>,
    pub(super) messages: Vec<Value>,
}

#[derive(Clone)]
pub(super) struct FolderEntry {
    pub(super) id: i32,
    pub(super) title: String,
    pub(super) icon: String,
    pub(super) unread_chats: i32,
    pub(super) unread_unmuted_chats: i32,
    pub(super) chat_ids: Vec<i64>,
}

impl ShowcaseDataset {
    pub(super) fn build(assets: ShowcaseAssets, mini_app_url: String) -> Self {
        let now = glib::DateTime::now_utc()
            .map(|dt| dt.to_unix() as i32)
            .unwrap_or(1_795_089_600);

        let mut users = HashMap::new();
        let mut user_full_infos = HashMap::new();

        // Users & Bots
        users.insert(
            USER_ME,
            make_user(
                USER_ME,
                "Alex",
                "Rivera",
                Some("arivera"),
                "14155550142",
                true,
                false,
                false,
                true,
                Some(FILE_AVATAR_ME),
                &assets,
                now,
            ),
        );
        user_full_infos.insert(
            USER_ME,
            make_user_full_info("Product designer & Linux desktop enthusiast in San Francisco.", None),
        );

        users.insert(
            USER_ELENA,
            make_user(
                USER_ELENA,
                "Elena",
                "Vance",
                Some("elenavance"),
                "14155550198",
                true,
                false,
                false,
                true,
                Some(FILE_AVATAR_ELENA),
                &assets,
                now,
            ),
        );
        user_full_infos.insert(
            USER_ELENA,
            make_user_full_info("Visual designer • Typography, hiking & specialty coffee", None),
        );

        users.insert(
            USER_MARCUS,
            make_user(
                USER_MARCUS,
                "Marcus",
                "Chen",
                Some("mchen_dev"),
                "14155550174",
                false,
                false,
                false,
                false,
                Some(FILE_AVATAR_MARCUS),
                &assets,
                now - 420,
            ),
        );
        users.insert(
            USER_SOPHIE,
            make_user(
                USER_SOPHIE,
                "Sophie",
                "Laurent",
                Some("sophiel"),
                "",
                false,
                false,
                false,
                true,
                None,
                &assets,
                now,
            ),
        );
        users.insert(
            USER_DANIEL,
            make_user(
                USER_DANIEL,
                "Daniel",
                "Park",
                Some("dpark"),
                "",
                false,
                false,
                false,
                false,
                None,
                &assets,
                now - 1800,
            ),
        );

        users.insert(
            USER_TRAVEL_BOT,
            make_user(
                USER_TRAVEL_BOT,
                "TravelBuddy",
                "",
                Some("TravelBuddyBot"),
                "",
                false,
                true,
                true,
                false,
                Some(FILE_AVATAR_BOT),
                &assets,
                now,
            ),
        );
        user_full_infos.insert(
            USER_TRAVEL_BOT,
            make_user_full_info(
                "Plan itineraries, track flights, and discover local coffee & stays right inside Telegram.",
                Some(json!({
                    "@type": "botInfo",
                    "short_description": "Instant trips, flights & city guides",
                    "description": "Use commands or open the Brew & Roast Mini App to manage bookings.",
                    "menu_button": {
                        "@type": "botMenuButton",
                        "text": "Open App",
                        "url": mini_app_url
                    },
                    "commands": [
                        { "@type": "botCommand", "command": "trips", "description": "View upcoming trips & boarding passes" },
                        { "@type": "botCommand", "command": "flights", "description": "Check live flight status & gates" },
                        { "@type": "botCommand", "command": "places", "description": "Saved cafes, trails & neighborhoods" },
                        { "@type": "botCommand", "command": "split", "description": "Split group travel expenses" },
                        { "@type": "botCommand", "command": "settings", "description": "Currency and alert preferences" }
                    ]
                })),
            ),
        );

        users.insert(
            USER_GIF_BOT,
            make_user(
                USER_GIF_BOT,
                "GIF Search",
                "",
                Some("gif"),
                "",
                false,
                true,
                true,
                false,
                None,
                &assets,
                now,
            ),
        );

        // Supergroups & Channels
        let mut supergroups = HashMap::new();
        let mut supergroup_full_infos = HashMap::new();

        supergroups.insert(
            SG_DESIGN,
            make_supergroup(SG_DESIGN, Some("design_eng"), 428, false, true, true),
        );
        supergroup_full_infos.insert(
            SG_DESIGN,
            json!({
                "@type": "supergroupFullInfo",
                "description": "GTK 4 / Libadwaita design critiques, tokens, and weekend photo threads.",
                "member_count": 428,
                "administrator_count": 6,
                "can_get_members": true,
                "is_all_history_available": true,
                "bot_commands": [
                    {
                        "@type": "botCommands",
                        "bot_user_id": USER_TRAVEL_BOT,
                        "commands": [
                            { "@type": "botCommand", "command": "poll", "description": "Create a quick sprint poll" },
                            { "@type": "botCommand", "command": "standup", "description": "Post daily update" }
                        ]
                    }
                ]
            }),
        );

        supergroups.insert(
            SG_GNOME_NEWS,
            make_supergroup(SG_GNOME_NEWS, Some("gnome_linux_daily"), 18_420, true, false, true),
        );
        supergroup_full_infos.insert(
            SG_GNOME_NEWS,
            json!({
                "@type": "supergroupFullInfo",
                "description": "Curated daily updates from the GNOME, Wayland, Rust, and Linux desktop ecosystem.",
                "member_count": 18_420,
                "can_get_members": false,
                "is_all_history_available": true
            }),
        );

        supergroups.insert(
            SG_LISBON_TRIP,
            make_supergroup(SG_LISBON_TRIP, None, 12, false, false, false),
        );
        supergroup_full_infos.insert(
            SG_LISBON_TRIP,
            json!({
                "@type": "supergroupFullInfo",
                "description": "Autumn long weekend in Lisbon — flights, Alfama apartments, and Tram 28 itinerary.",
                "member_count": 12,
                "can_get_members": true,
                "is_all_history_available": true
            }),
        );

        supergroups.insert(
            SG_RUST_SYSTEMS,
            make_supergroup(SG_RUST_SYSTEMS, Some("rust_systems_notes"), 9_650, true, false, false),
        );
        supergroup_full_infos.insert(
            SG_RUST_SYSTEMS,
            json!({
                "@type": "supergroupFullInfo",
                "description": "Zero-copy systems programming, async runtimes, and native Linux tooling.",
                "member_count": 9_650,
                "can_get_members": false,
                "is_all_history_available": true
            }),
        );

        // Build rich realistic messages for each chat
        let design_messages = build_design_group_messages(now, &assets);
        let elena_messages = build_elena_messages(now, &assets);
        let saved_messages = build_saved_messages(now, &assets);
        let bot_messages = build_travel_bot_messages(now, &mini_app_url);
        let gnome_messages = build_gnome_channel_messages(now, &assets);
        let marcus_messages = build_marcus_messages(now);
        let lisbon_messages = build_lisbon_group_messages(now, &assets);
        let daniel_messages = build_daniel_messages(now);
        let rust_messages = build_rust_channel_messages(now);

        let pinned_messages = HashMap::from([(
            CHAT_DESIGN,
            vec![design_messages[0].clone(), design_messages[2].clone()],
        )]);

        let forum_topics = HashMap::from([(
            CHAT_DESIGN,
            vec![
                make_forum_topic(CHAT_DESIGN, 1, "General", true, 0, design_messages.last().cloned(), USER_ELENA, 0x6FB9F0),
                make_forum_topic(CHAT_DESIGN, 2, "Design System", true, 3, None, USER_ME, 0xCB86DB),
                make_forum_topic(CHAT_DESIGN, 3, "Releases", false, 1, None, USER_MARCUS, 0x8EEE98),
                make_forum_topic(CHAT_DESIGN, 4, "Weekend Photos", false, 0, None, USER_SOPHIE, 0xFFD67E),
            ],
        )]);

        // Build ordered chat list (top pinned, then chronological)
        let mut chats = Vec::new();
        let mut push_chat = |chat_id: i64,
                             chat_json: Value,
                             main_order: i64,
                             pinned: bool,
                             folder_ids: &[i32],
                             messages: Vec<Value>| {
            let mut positions = vec![json!({
                "@type": "chatPosition",
                "list": { "@type": "chatListMain" },
                "order": main_order.to_string(),
                "is_pinned": pinned
            })];
            for &fid in folder_ids {
                positions.push(json!({
                    "@type": "chatPosition",
                    "list": { "@type": "chatListFolder", "chat_folder_id": fid },
                    "order": main_order.to_string(),
                    "is_pinned": pinned
                }));
            }
            chats.push(ChatEntry {
                chat_id,
                chat_json,
                positions,
                messages,
            });
        };

        push_chat(
            CHAT_DESIGN,
            make_chat(
                CHAT_DESIGN,
                json!({ "@type": "chatTypeSupergroup", "supergroup_id": SG_DESIGN, "is_channel": false }),
                "Design & Engineering",
                Some(FILE_AVATAR_DESIGN),
                &assets,
                0,
                0,
                false,
                true,
                0,
                design_messages.last().cloned(),
            ),
            9_000_000_090,
            true,
            &[FOLDER_WORK],
            design_messages,
        );

        push_chat(
            CHAT_ELENA,
            make_chat(
                CHAT_ELENA,
                json!({ "@type": "chatTypePrivate", "user_id": USER_ELENA }),
                "Elena Vance",
                Some(FILE_AVATAR_ELENA),
                &assets,
                2,
                0,
                false,
                false,
                0,
                elena_messages.last().cloned(),
            ),
            9_000_000_080,
            true,
            &[FOLDER_FRIENDS, FOLDER_WORK],
            elena_messages,
        );

        push_chat(
            CHAT_SAVED,
            make_chat(
                CHAT_SAVED,
                json!({ "@type": "chatTypePrivate", "user_id": USER_ME }),
                "Saved Messages",
                None,
                &assets,
                0,
                0,
                false,
                false,
                0,
                saved_messages.last().cloned(),
            ),
            9_000_000_070,
            true,
            &[FOLDER_WORK],
            saved_messages,
        );

        push_chat(
            CHAT_TRAVEL_BOT,
            make_chat(
                CHAT_TRAVEL_BOT,
                json!({ "@type": "chatTypePrivate", "user_id": USER_TRAVEL_BOT }),
                "TravelBuddy",
                Some(FILE_AVATAR_BOT),
                &assets,
                1,
                0,
                false,
                false,
                402, // Message carrying ReplyMarkup::ShowKeyboard
                bot_messages.last().cloned(),
            ),
            8_000_000_060,
            false,
            &[FOLDER_BOTS],
            bot_messages,
        );

        push_chat(
            CHAT_GNOME_NEWS,
            make_chat(
                CHAT_GNOME_NEWS,
                json!({ "@type": "chatTypeSupergroup", "supergroup_id": SG_GNOME_NEWS, "is_channel": true }),
                "GNOME & Linux Daily",
                Some(FILE_AVATAR_GNOME),
                &assets,
                14,
                0,
                true,
                false,
                0,
                gnome_messages.last().cloned(),
            ),
            8_000_000_050,
            false,
            &[FOLDER_CHANNELS],
            gnome_messages,
        );

        push_chat(
            CHAT_MARCUS,
            make_chat(
                CHAT_MARCUS,
                json!({ "@type": "chatTypePrivate", "user_id": USER_MARCUS }),
                "Marcus Chen",
                Some(FILE_AVATAR_MARCUS),
                &assets,
                1,
                1,
                false,
                false,
                0,
                marcus_messages.last().cloned(),
            ),
            8_000_000_040,
            false,
            &[FOLDER_WORK, FOLDER_FRIENDS],
            marcus_messages,
        );

        push_chat(
            CHAT_LISBON_TRIP,
            make_chat(
                CHAT_LISBON_TRIP,
                json!({ "@type": "chatTypeSupergroup", "supergroup_id": SG_LISBON_TRIP, "is_channel": false }),
                "Weekend in Lisbon",
                Some(FILE_AVATAR_LISBON),
                &assets,
                5,
                0,
                false,
                false,
                0,
                lisbon_messages.last().cloned(),
            ),
            8_000_000_030,
            false,
            &[FOLDER_FRIENDS],
            lisbon_messages,
        );

        push_chat(
            CHAT_DANIEL,
            make_chat(
                CHAT_DANIEL,
                json!({ "@type": "chatTypePrivate", "user_id": USER_DANIEL }),
                "Daniel Park",
                None,
                &assets,
                0,
                0,
                false,
                false,
                0,
                daniel_messages.last().cloned(),
            ),
            8_000_000_020,
            false,
            &[FOLDER_FRIENDS],
            daniel_messages,
        );

        push_chat(
            CHAT_RUST_SYSTEMS,
            make_chat(
                CHAT_RUST_SYSTEMS,
                json!({ "@type": "chatTypeSupergroup", "supergroup_id": SG_RUST_SYSTEMS, "is_channel": true }),
                "Rust & Systems",
                Some(FILE_AVATAR_RUST),
                &assets,
                0,
                0,
                true,
                false,
                0,
                rust_messages.last().cloned(),
            ),
            8_000_000_010,
            false,
            &[FOLDER_CHANNELS, FOLDER_WORK],
            rust_messages,
        );

        let chat_by_id = chats
            .iter()
            .enumerate()
            .map(|(i, c)| (c.chat_id, i))
            .collect();

        let folders = vec![
            FolderEntry {
                id: FOLDER_WORK,
                title: "Work".into(),
                icon: "Work".into(),
                unread_chats: 2,
                unread_unmuted_chats: 2,
                chat_ids: vec![CHAT_DESIGN, CHAT_ELENA, CHAT_SAVED, CHAT_MARCUS, CHAT_RUST_SYSTEMS],
            },
            FolderEntry {
                id: FOLDER_FRIENDS,
                title: "Friends".into(),
                icon: "Private".into(),
                unread_chats: 3,
                unread_unmuted_chats: 3,
                chat_ids: vec![CHAT_ELENA, CHAT_MARCUS, CHAT_LISBON_TRIP, CHAT_DANIEL],
            },
            FolderEntry {
                id: FOLDER_CHANNELS,
                title: "Channels".into(),
                icon: "Channels".into(),
                unread_chats: 14,
                unread_unmuted_chats: 0,
                chat_ids: vec![CHAT_GNOME_NEWS, CHAT_RUST_SYSTEMS],
            },
            FolderEntry {
                id: FOLDER_BOTS,
                title: "Bots".into(),
                icon: "Bots".into(),
                unread_chats: 1,
                unread_unmuted_chats: 1,
                chat_ids: vec![CHAT_TRAVEL_BOT],
            },
        ];

        Self {
            now,
            assets,
            mini_app_url,
            users,
            user_full_infos,
            supergroups,
            supergroup_full_infos,
            chats,
            chat_by_id,
            folders,
            forum_topics,
            pinned_messages,
        }
    }

    pub(super) fn sticker_set_json(&self) -> Value {
        let stickers = vec![
            make_tgs_sticker(9001, STICKER_SET_ID, "⭐", FILE_STICKER_STARS, &self.assets),
            make_tgs_sticker(9002, STICKER_SET_ID, "🎁", FILE_STICKER_GIFT, &self.assets),
            make_tgs_sticker(9003, STICKER_SET_ID, "✨", FILE_STICKER_SENT, &self.assets),
            make_tgs_sticker(9004, STICKER_SET_ID, "🧭", FILE_STICKER_COMPASS, &self.assets),
            make_tgs_sticker(9005, STICKER_SET_ID, "🎙", FILE_STICKER_SPARKLE, &self.assets),
        ];
        json!({
            "@type": "stickerSet",
            "id": STICKER_SET_ID.to_string(),
            "title": "Adwaita Highlights",
            "name": "adwaita_highlights",
            "sticker_type": { "@type": "stickerTypeRegular" },
            "is_installed": true,
            "is_official": true,
            "stickers": stickers
        })
    }

    pub(super) fn sticker_set_info_json(&self) -> Value {
        let covers = vec![
            make_tgs_sticker(9001, STICKER_SET_ID, "⭐", FILE_STICKER_STARS, &self.assets),
            make_tgs_sticker(9002, STICKER_SET_ID, "🎁", FILE_STICKER_GIFT, &self.assets),
            make_tgs_sticker(9003, STICKER_SET_ID, "✨", FILE_STICKER_SENT, &self.assets),
            make_tgs_sticker(9004, STICKER_SET_ID, "🧭", FILE_STICKER_COMPASS, &self.assets),
            make_tgs_sticker(9005, STICKER_SET_ID, "🎙", FILE_STICKER_SPARKLE, &self.assets),
        ];
        json!({
            "@type": "stickerSetInfo",
            "id": STICKER_SET_ID.to_string(),
            "title": "Adwaita Highlights",
            "name": "adwaita_highlights",
            "sticker_type": { "@type": "stickerTypeRegular" },
            "is_installed": true,
            "is_official": true,
            "size": covers.len(),
            "covers": covers
        })
    }

    pub(super) fn inline_results_json(&self) -> Value {
        let items = [
            ("gif-1", "Alpine Sunset", FILE_PHOTO_ALPINE),
            ("gif-2", "Coastal Lighthouse", FILE_PHOTO_LIGHTHOUSE),
            ("gif-3", "Arctic Aurora", FILE_PHOTO_AURORA),
            ("gif-4", "Lisbon Tram 28", FILE_PHOTO_LISBON),
            ("gif-5", "Roastery Pour-Over", FILE_PHOTO_COFFEE),
            ("gif-6", "Studio Workspace", FILE_PHOTO_WORKSPACE),
        ];
        let results: Vec<Value> = items
            .iter()
            .map(|&(id, title, file_id)| {
                json!({
                    "@type": "inlineQueryResultPhoto",
                    "id": id,
                    "title": title,
                    "description": "High-resolution photo",
                    "photo": make_photo_obj(file_id, &self.assets)
                })
            })
            .collect();

        json!({
            "@type": "inlineQueryResults",
            "inline_query_id": "88442211",
            "button": {
                "@type": "inlineQueryResultsButton",
                "text": "Browse curated packs",
                "type": { "@type": "inlineQueryResultsButtonTypeStartBot", "parameter": "gallery" }
            },
            "results": results,
            "next_offset": ""
        })
    }
}

// =============================================================================
// Chat conversation builders (realistic everyday content)
// =============================================================================

fn build_design_group_messages(now: i32, assets: &ShowcaseAssets) -> Vec<Value> {
    let album_id = "990011223344";
    let voice_waveform = glib::base64_encode(&voice_recorder::pack_waveform(&[
        0.18, 0.36, 0.72, 0.88, 0.54, 0.30, 0.65, 0.94, 0.76, 0.42, 0.26, 0.60, 0.86, 0.92, 0.58,
        0.34, 0.70, 0.82, 0.48, 0.24, 0.66, 0.90, 0.62, 0.38, 0.52, 0.78, 0.44, 0.22,
    ]))
    .to_string();

    vec![
        // 101: Pinned announcement (older)
        make_message(
            CHAT_DESIGN,
            101,
            USER_MARCUS,
            false,
            now - 5400,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "Weekly design & desktop sync moved to Thursday 15:00 CET — add your topics before noon.",
                    "entities": []
                }
            }),
            None,
            Some(1),
            None,
            None,
            None,
            true,
            0,
            "0",
        ),
        // 102: Animated TGS sticker (older in history)
        make_message(
            CHAT_DESIGN,
            102,
            USER_ELENA,
            false,
            now - 3600,
            json!({
                "@type": "messageSticker",
                "sticker": make_tgs_sticker(9001, STICKER_SET_ID, "⭐", FILE_STICKER_STARS, assets),
                "is_premium": false
            }),
            None,
            Some(1),
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        // 103: Formatted text update with inline code & edited tag
        make_message(
            CHAT_DESIGN,
            103,
            USER_MARCUS,
            false,
            now - 2400,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "Updated the shared spacing tokens in style.css — looks crisp in both light and dark themes.",
                    "entities": [
                        { "@type": "textEntity", "offset": 37, "length": 9, "type": { "@type": "textEntityTypeCode" } }
                    ]
                }
            }),
            Some(json!({ "@type": "messageReplyToMessage", "chat_id": CHAT_DESIGN, "message_id": 101 })),
            Some(1),
            Some(make_reactions(&[("👏", 4, false)])),
            None,
            None,
            true,
            now - 2310,
            "0",
        ),
        // 104, 105, 106: 3-photo Media Album collage (portrait hero + 2 landscapes)
        make_message(
            CHAT_DESIGN,
            104,
            USER_ELENA,
            false,
            now - 900,
            json!({
                "@type": "messagePhoto",
                "photo": make_photo_obj(FILE_PHOTO_ALPINE, assets),
                "caption": {
                    "@type": "formattedText",
                    "text": "Weekend shots from the coast & alpine pass — golden hour was unreal 🏔️",
                    "entities": []
                }
            }),
            None,
            Some(1),
            Some(make_reactions(&[("🔥", 12, true), ("❤️", 8, false), ("👍", 5, false)])),
            None,
            None,
            false,
            0,
            album_id,
        ),
        make_message(
            CHAT_DESIGN,
            105,
            USER_ELENA,
            false,
            now - 900,
            json!({
                "@type": "messagePhoto",
                "photo": make_photo_obj(FILE_PHOTO_LIGHTHOUSE, assets),
                "caption": { "@type": "formattedText", "text": "", "entities": [] }
            }),
            None,
            Some(1),
            None,
            None,
            None,
            false,
            0,
            album_id,
        ),
        make_message(
            CHAT_DESIGN,
            106,
            USER_ELENA,
            false,
            now - 900,
            json!({
                "@type": "messagePhoto",
                "photo": make_photo_obj(FILE_PHOTO_WORKSPACE, assets),
                "caption": { "@type": "formattedText", "text": "", "entities": [] }
            }),
            None,
            Some(1),
            None,
            None,
            None,
            false,
            0,
            album_id,
        ),
        // 107: Outgoing Voice Note replying to Album (real 5-bit waveform synced with MediaPlayerBar!)
        make_message(
            CHAT_DESIGN,
            MSG_DESIGN_VOICE,
            USER_ME,
            true,
            now - 95,
            json!({
                "@type": "messageVoiceNote",
                "voice_note": {
                    "@type": "voiceNote",
                    "duration": 24,
                    "waveform": voice_waveform,
                    "mime_type": "audio/ogg",
                    "voice": make_file_obj(FILE_VOICE_DESIGN, assets)
                },
                "caption": { "@type": "formattedText", "text": "", "entities": [] },
                "is_listened": true
            }),
            Some(json!({ "@type": "messageReplyToMessage", "chat_id": CHAT_DESIGN, "message_id": 104 })),
            Some(1),
            Some(make_reactions(&[("🎉", 4, false), ("🔥", 3, true)])),
            None,
            None,
            false,
            0,
            "0",
        ),
    ]
}

fn build_elena_messages(now: i32, assets: &ShowcaseAssets) -> Vec<Value> {
    vec![
        make_message(
            CHAT_ELENA,
            201,
            USER_ELENA,
            false,
            now - 4200,
            json!({
                "@type": "messagePhoto",
                "photo": make_photo_obj(FILE_PHOTO_LISBON, assets),
                "caption": {
                    "@type": "formattedText",
                    "text": "Found that yellow tram corner near Miradouro de Santa Luzia!",
                    "entities": []
                }
            }),
            None,
            None,
            Some(make_reactions(&[("😍", 2, true)])),
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_ELENA,
            202,
            USER_ME,
            true,
            now - 3600,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "That lighting is incredible — let's save this spot for Saturday morning.",
                    "entities": []
                }
            }),
            Some(json!({ "@type": "messageReplyToMessage", "chat_id": CHAT_ELENA, "message_id": 201 })),
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_ELENA,
            203,
            USER_ELENA,
            false,
            now - 2400,
            json!({
                "@type": "messageDocument",
                "document": {
                    "@type": "document",
                    "file_name": "Q4-Design-Tokens.pdf",
                    "mime_type": "application/pdf",
                    "document": make_file_obj(FILE_DOC_SPEC, assets)
                },
                "caption": {
                    "@type": "formattedText",
                    "text": "Updated typography & elevation spec before tomorrow's review.",
                    "entities": []
                }
            }),
            None,
            None,
            Some(make_reactions(&[("👍", 1, true)])),
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_ELENA,
            204,
            USER_ME,
            true,
            now - 1100,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "Got it, thanks! Grabbing coffee at Brew & Roast around 15:30 — want your usual oat flat white?",
                    "entities": []
                }
            }),
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_ELENA,
            205,
            USER_ELENA,
            false,
            now - 240,
            json!({
                "@type": "messagePhoto",
                "photo": make_photo_obj(FILE_PHOTO_LISBON, assets),
                "caption": {
                    "@type": "formattedText",
                    "text": "Yes please! Meet by Tram 28 before grabbing coffee ☕",
                    "entities": []
                }
            }),
            None,
            None,
            Some(make_reactions(&[("☕", 2, true), ("❤️", 1, false)])),
            None,
            None,
            false,
            0,
            "0",
        ),
    ]
}

fn build_saved_messages(now: i32, assets: &ShowcaseAssets) -> Vec<Value> {
    vec![
        make_message(
            CHAT_SAVED,
            301,
            USER_ME,
            true,
            now - 7200,
            json!({
                "@type": "messageSticker",
                "sticker": make_tgs_sticker(9001, STICKER_SET_ID, "⭐", FILE_STICKER_STARS, assets),
                "is_premium": false
            }),
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_SAVED,
            302,
            USER_ME,
            true,
            now - 3900,
            json!({
                "@type": "messageSticker",
                "sticker": make_tgs_sticker(9003, STICKER_SET_ID, "✨", FILE_STICKER_SENT, assets),
                "is_premium": false
            }),
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_SAVED,
            303,
            USER_ME,
            true,
            now - 1800,
            json!({
                "@type": "messageSticker",
                "sticker": make_tgs_sticker(9004, STICKER_SET_ID, "🧭", FILE_STICKER_COMPASS, assets),
                "is_premium": false
            }),
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_SAVED,
            304,
            USER_ME,
            true,
            now - 900,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "Packing checklist: passport, USB-C hub, Fujifilm X100VI, rain shell, oat-milk cafe list.",
                    "entities": []
                }
            }),
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
    ]
}

fn build_travel_bot_messages(now: i32, mini_app_url: &str) -> Vec<Value> {
    vec![
        make_message(
            CHAT_TRAVEL_BOT,
            401,
            USER_ME,
            true,
            now - 900,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "/trips",
                    "entities": [
                        { "@type": "textEntity", "offset": 0, "length": 6, "type": { "@type": "textEntityTypeBotCommand" } }
                    ]
                }
            }),
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_TRAVEL_BOT,
            402,
            USER_TRAVEL_BOT,
            false,
            now - 880,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "Upcoming Trip: Lisbon (Oct 18–22)\n• Flight TP 236 • On time (Gate G4)\n• Check-in: Alfama Terrace Loft, 15:00\n\nPick an action below, or type @gif to share destination previews:",
                    "entities": [
                        { "@type": "textEntity", "offset": 0, "length": 33, "type": { "@type": "textEntityTypeBold" } }
                    ]
                }
            }),
            None,
            None,
            None,
            Some(json!({
                "@type": "replyMarkupInlineKeyboard",
                "rows": [
                    [
                        {
                            "@type": "inlineKeyboardButton",
                            "text": "Open Brew & Roast App",
                            "style": { "@type": "buttonStylePrimary" },
                            "type": { "@type": "inlineKeyboardButtonTypeWebApp", "url": mini_app_url }
                        },
                        {
                            "@type": "inlineKeyboardButton",
                            "text": "Copy Booking Ref",
                            "style": { "@type": "buttonStyleDefault" },
                            "type": { "@type": "inlineKeyboardButtonTypeCopyText", "text": "TP236-LIS-8841" }
                        }
                    ],
                    [
                        {
                            "@type": "inlineKeyboardButton",
                            "text": "Live Boarding Pass",
                            "style": { "@type": "buttonStyleSuccess" },
                            "type": { "@type": "inlineKeyboardButtonTypeUrl", "url": "https://example.org/boarding" }
                        },
                        {
                            "@type": "inlineKeyboardButton",
                            "text": "Share via @gif",
                            "style": { "@type": "buttonStyleDefault" },
                            "type": {
                                "@type": "inlineKeyboardButtonTypeSwitchInline",
                                "query": "lisbon",
                                "target_chat": { "@type": "targetChatCurrent" }
                            }
                        }
                    ]
                ]
            })),
            // Wait: `402` carries the inline keyboard, and `403` carries the ReplyKeyboard!
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_TRAVEL_BOT,
            403,
            USER_TRAVEL_BOT,
            false,
            now - 870,
            json!({
                "@type": "messageText",
                "text": {
                    "@type": "formattedText",
                    "text": "Quick shortcuts enabled on the keyboard below.",
                    "entities": []
                }
            }),
            None,
            None,
            None,
            Some(json!({
                "@type": "replyMarkupShowKeyboard",
                "rows": [
                    [
                        { "@type": "keyboardButton", "text": "✈️ Flight Status", "style": { "@type": "buttonStylePrimary" }, "type": { "@type": "keyboardButtonTypeText" } },
                        { "@type": "keyboardButton", "text": "☕ Order Coffee App", "style": { "@type": "buttonStyleDefault" }, "type": { "@type": "keyboardButtonTypeWebApp", "url": mini_app_url } }
                    ],
                    [
                        { "@type": "keyboardButton", "text": "📍 Share Location", "style": { "@type": "buttonStyleDefault" }, "type": { "@type": "keyboardButtonTypeRequestLocation" } },
                        { "@type": "keyboardButton", "text": "👥 Invite Travel Group", "style": { "@type": "buttonStyleDefault" }, "type": { "@type": "keyboardButtonTypeRequestChat", "id": 1 } }
                    ]
                ],
                "is_persistent": true,
                "resize_keyboard": true,
                "one_time": false,
                "is_personal": true,
                "input_field_placeholder": "Ask TravelBuddy or type @gif…"
            })),
            None,
            false,
            0,
            "0",
        ),
    ]
}

fn build_gnome_channel_messages(now: i32, assets: &ShowcaseAssets) -> Vec<Value> {
    vec![make_message(
        CHAT_GNOME_NEWS,
        501,
        USER_MARCUS,
        false,
        now - 1400,
        json!({
            "@type": "messagePhoto",
            "photo": make_photo_obj(FILE_PHOTO_AURORA, assets),
            "caption": {
                "@type": "formattedText",
                "text": "GNOME 48 & Libadwaita 1.8 bring smoother Wayland frame pacing, adaptive dialogs, and sharper dark/light surfaces.",
                "entities": []
            }
        }),
        None,
        None,
        Some(make_reactions(&[("🔥", 342, true), ("❤️", 189, false)])),
        None,
        Some(12_480),
        false,
        0,
        "0",
    )]
}

fn build_marcus_messages(now: i32) -> Vec<Value> {
    vec![make_message(
        CHAT_MARCUS,
        601,
        USER_MARCUS,
        false,
        now - 2700,
        json!({
            "@type": "messageText",
            "text": {
                "@type": "formattedText",
                "text": "Hey @arivera — pushed the icon polish branch, let me know how it looks on HiDPI!",
                "entities": [
                    { "@type": "textEntity", "offset": 4, "length": 8, "type": { "@type": "textEntityTypeMention" } }
                ]
            }
        }),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        "0",
    )]
}

fn build_lisbon_group_messages(now: i32, assets: &ShowcaseAssets) -> Vec<Value> {
    vec![
        make_message(
            CHAT_LISBON_TRIP,
            701,
            USER_SOPHIE,
            false,
            now - 5100,
            json!({
                "@type": "messagePhoto",
                "photo": make_photo_obj(FILE_PHOTO_LISBON, assets),
                "caption": {
                    "@type": "formattedText",
                    "text": "Booked the Alfama loft with a balcony view over the Tagus!",
                    "entities": []
                }
            }),
            None,
            None,
            Some(make_reactions(&[("🔥", 7, true), ("❤️", 4, false)])),
            None,
            None,
            false,
            0,
            "0",
        ),
        make_message(
            CHAT_LISBON_TRIP,
            702,
            USER_SOPHIE,
            false,
            now - 1400,
            json!({
                "@type": "messagePoll",
                "poll": {
                    "@type": "poll",
                    "id": "660702",
                    "question": {
                        "@type": "formattedText",
                        "text": "Where should we host next month's team offsite?",
                        "entities": []
                    },
                    "options": [
                        { "@type": "pollOption", "text": { "@type": "formattedText", "text": "Lisbon — Alfama & coast", "entities": [] }, "voter_count": 14, "vote_percentage": 56, "is_chosen": true, "is_being_chosen": false },
                        { "@type": "pollOption", "text": { "@type": "formattedText", "text": "Zurich — Alpine lakes", "entities": [] }, "voter_count": 7, "vote_percentage": 28, "is_chosen": false, "is_being_chosen": false },
                        { "@type": "pollOption", "text": { "@type": "formattedText", "text": "Copenhagen — Harbor studio", "entities": [] }, "voter_count": 4, "vote_percentage": 16, "is_chosen": false, "is_being_chosen": false }
                    ],
                    "total_voter_count": 25,
                    "is_anonymous": false,
                    "type": { "@type": "pollTypeRegular", "allow_multiple_answers": false },
                    "is_closed": false
                }
            }),
            None,
            None,
            Some(make_reactions(&[("✈️", 6, true)])),
            None,
            None,
            false,
            0,
            "0",
        ),
    ]
}

fn build_daniel_messages(now: i32) -> Vec<Value> {
    vec![make_message(
        CHAT_DANIEL,
        801,
        USER_ME,
        true,
        now - 8400,
        json!({
            "@type": "messageText",
            "text": {
                "@type": "formattedText",
                "text": "See you at 18:30 near the Embarcadero ferry terminal.",
                "entities": []
            }
        }),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        "0",
    )]
}

fn build_rust_channel_messages(now: i32) -> Vec<Value> {
    vec![make_message(
        CHAT_RUST_SYSTEMS,
        901,
        USER_DANIEL,
        false,
        now - 14_400,
        json!({
            "@type": "messageText",
            "text": {
                "@type": "formattedText",
                "text": "Benchmarking zero-copy DMABuf frames and async LRU texture caches on Linux Wayland.",
                "entities": []
            }
        }),
        None,
        None,
        Some(make_reactions(&[("⚡", 94, false)])),
        None,
        Some(6_120),
        false,
        0,
        "0",
    )]
}

// =============================================================================
// JSON builders for TDLib types
// =============================================================================

#[allow(clippy::too_many_arguments)]
fn make_user(
    id: i64,
    first_name: &str,
    last_name: &str,
    username: Option<&str>,
    phone: &str,
    is_premium: bool,
    is_bot: bool,
    is_verified: bool,
    is_online: bool,
    avatar_file_id: Option<i32>,
    assets: &ShowcaseAssets,
    now: i32,
) -> Value {
    let status = if is_bot {
        json!({ "@type": "userStatusEmpty" })
    } else if is_online {
        json!({ "@type": "userStatusOnline", "expires": now + 600 })
    } else {
        json!({ "@type": "userStatusOffline", "was_online": now - 900 })
    };

    let usernames = username.map(|u| {
        json!({
            "@type": "usernames",
            "active_usernames": [u],
            "disabled_usernames": [],
            "editable_username": u
        })
    });

    let user_type = if is_bot {
        json!({
            "@type": "userTypeBot",
            "can_join_groups": true,
            "can_read_all_group_messages": true,
            "is_inline": true,
            "inline_query_placeholder": "Search GIFs & photos…",
            "has_main_web_app": true
        })
    } else {
        json!({ "@type": "userTypeRegular" })
    };

    let profile_photo = avatar_file_id.map(|fid| {
        let f = make_file_obj(fid, assets);
        json!({
            "@type": "profilePhoto",
            "id": (fid as i64 * 100).to_string(),
            "small": f,
            "big": f,
            "minithumbnail": make_minithumbnail_obj(fid, assets)
        })
    });

    let verification_status = is_verified.then(|| {
        json!({
            "@type": "verificationStatus",
            "is_verified": true,
            "is_scam": false,
            "is_fake": false
        })
    });

    json!({
        "@type": "user",
        "id": id,
        "first_name": first_name,
        "last_name": last_name,
        "usernames": usernames,
        "phone_number": phone,
        "status": status,
        "profile_photo": profile_photo,
        "accent_color_id": (id.abs() % 7) as i32,
        "is_contact": !is_bot,
        "is_mutual_contact": !is_bot,
        "is_premium": is_premium,
        "verification_status": verification_status,
        "have_access": true,
        "type": user_type
    })
}

fn make_user_full_info(bio: &str, bot_info: Option<Value>) -> Value {
    json!({
        "@type": "userFullInfo",
        "bio": { "@type": "formattedText", "text": bio, "entities": [] },
        "group_in_common_count": 3,
        "bot_info": bot_info
    })
}

fn make_supergroup(
    id: i64,
    username: Option<&str>,
    member_count: i32,
    is_channel: bool,
    is_forum: bool,
    is_verified: bool,
) -> Value {
    let usernames = username.map(|u| {
        json!({
            "@type": "usernames",
            "active_usernames": [u],
            "disabled_usernames": [],
            "editable_username": u
        })
    });
    let verification_status = is_verified.then(|| {
        json!({
            "@type": "verificationStatus",
            "is_verified": true,
            "is_scam": false,
            "is_fake": false
        })
    });
    json!({
        "@type": "supergroup",
        "id": id,
        "usernames": usernames,
        "status": { "@type": "chatMemberStatusMember", "member_until_date": 0 },
        "member_count": member_count,
        "is_channel": is_channel,
        "is_forum": is_forum,
        "verification_status": verification_status
    })
}

#[allow(clippy::too_many_arguments)]
fn make_chat(
    id: i64,
    chat_type: Value,
    title: &str,
    avatar_file_id: Option<i32>,
    assets: &ShowcaseAssets,
    unread_count: i32,
    unread_mention_count: i32,
    muted: bool,
    view_as_topics: bool,
    reply_markup_message_id: i64,
    last_message: Option<Value>,
) -> Value {
    let photo = avatar_file_id.map(|fid| {
        let f = make_file_obj(fid, assets);
        json!({
            "@type": "chatPhotoInfo",
            "small": f,
            "big": f,
            "minithumbnail": make_minithumbnail_obj(fid, assets)
        })
    });

    let last_read_outbox_message_id = last_message
        .as_ref()
        .and_then(|m| m["id"].as_i64())
        .unwrap_or(0);

    // Note: for TravelBuddy Bot, reply_markup_message_id points to message 403 (`ShowKeyboard`)
    let effective_reply_markup_id = if id == CHAT_TRAVEL_BOT {
        403
    } else {
        reply_markup_message_id
    };

    json!({
        "@type": "chat",
        "id": id,
        "type": chat_type,
        "title": title,
        "photo": photo,
        "accent_color_id": (id.abs() % 7) as i32,
        "permissions": {
            "@type": "chatPermissions",
            "can_send_basic_messages": true,
            "can_send_audios": true,
            "can_send_documents": true,
            "can_send_photos": true,
            "can_send_videos": true,
            "can_send_video_notes": true,
            "can_send_voice_notes": true,
            "can_send_polls": true,
            "can_send_other_messages": true,
            "can_add_link_previews": true,
            "can_pin_messages": true
        },
        "last_message": last_message,
        "positions": [],
        "view_as_topics": view_as_topics,
        "can_be_deleted_only_for_self": true,
        "can_be_deleted_for_all_users": true,
        "unread_count": unread_count,
        "last_read_inbox_message_id": if unread_count == 0 { last_read_outbox_message_id } else { 0 },
        "last_read_outbox_message_id": last_read_outbox_message_id,
        "unread_mention_count": unread_mention_count,
        "notification_settings": {
            "@type": "chatNotificationSettings",
            "use_default_mute_for": !muted,
            "mute_for": if muted { 2_147_483_647 } else { 0 },
            "use_default_sound": true,
            "use_default_show_preview": true,
            "show_preview": true
        },
        "available_reactions": {
            "@type": "chatAvailableReactionsAll",
            "max_reaction_count": 11
        },
        "reply_markup_message_id": effective_reply_markup_id
    })
}

#[allow(clippy::too_many_arguments)]
fn make_forum_topic(
    chat_id: i64,
    topic_id: i32,
    name: &str,
    is_pinned: bool,
    unread_count: i32,
    last_message: Option<Value>,
    creator_id: i64,
    color: i32,
) -> Value {
    let order = if is_pinned { 1_000_000_i64 } else { 0 } + (100 - topic_id as i64);
    json!({
        "@type": "forumTopic",
        "info": {
            "@type": "forumTopicInfo",
            "chat_id": chat_id,
            "forum_topic_id": topic_id,
            "name": name,
            "icon": { "@type": "forumTopicIcon", "color": color, "custom_emoji_id": "0" },
            "creator_id": { "@type": "messageSenderUser", "user_id": creator_id },
            "is_general": topic_id == 1,
            "is_closed": false,
            "is_hidden": false
        },
        "order": order.to_string(),
        "is_pinned": is_pinned,
        "unread_count": unread_count,
        "last_message": last_message,
        "notification_settings": {
            "@type": "chatNotificationSettings",
            "use_default_mute_for": true,
            "use_default_sound": true,
            "use_default_show_preview": true,
            "show_preview": true
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn make_message(
    chat_id: i64,
    id: i64,
    sender_user_id: i64,
    is_outgoing: bool,
    date: i32,
    content: Value,
    reply_to: Option<Value>,
    forum_topic_id: Option<i32>,
    reactions: Option<Value>,
    reply_markup: Option<Value>,
    view_count: Option<i32>,
    is_pinned: bool,
    edit_date: i32,
    media_album_id: &str,
) -> Value {
    let topic_id = forum_topic_id.map(|tid| {
        json!({
            "@type": "messageTopicForum",
            "forum_topic_id": tid
        })
    });

    let interaction_info = if reactions.is_some() || view_count.is_some() {
        Some(json!({
            "@type": "messageInteractionInfo",
            "view_count": view_count.unwrap_or(0),
            "forward_count": 0,
            "reactions": reactions
        }))
    } else {
        None
    };

    json!({
        "@type": "message",
        "id": id,
        "sender_id": { "@type": "messageSenderUser", "user_id": sender_user_id },
        "chat_id": chat_id,
        "is_outgoing": is_outgoing,
        "is_pinned": is_pinned,
        "can_be_saved": true,
        "is_channel_post": view_count.is_some(),
        "date": date,
        "edit_date": edit_date,
        "interaction_info": interaction_info,
        "reply_to": reply_to,
        "topic_id": topic_id,
        "media_album_id": media_album_id,
        "content": content,
        "reply_markup": reply_markup
    })
}

fn make_reactions(items: &[(&str, i32, bool)]) -> Value {
    let list: Vec<Value> = items
        .iter()
        .map(|&(emoji, count, is_chosen)| {
            json!({
                "@type": "messageReaction",
                "type": { "@type": "reactionTypeEmoji", "emoji": emoji },
                "total_count": count,
                "is_chosen": is_chosen
            })
        })
        .collect();
    json!({
        "@type": "messageReactions",
        "reactions": list,
        "are_tags": false
    })
}

pub(super) fn make_file_obj(file_id: i32, assets: &ShowcaseAssets) -> Value {
    let (path, size) = assets
        .get(file_id)
        .map(|a| (a.path.to_string_lossy().into_owned(), a.size))
        .unwrap_or_else(|| (String::new(), 0));
    let completed = !path.is_empty();
    json!({
        "@type": "file",
        "id": file_id,
        "size": size,
        "expected_size": size,
        "local": {
            "@type": "localFile",
            "path": path,
            "can_be_downloaded": true,
            "can_be_deleted": completed,
            "is_downloading_active": false,
            "is_downloading_completed": completed,
            "downloaded_prefix_size": if completed { size } else { 0 },
            "downloaded_size": if completed { size } else { 0 }
        },
        "remote": {
            "@type": "remoteFile",
            "id": format!("showcase-remote-{file_id}"),
            "unique_id": format!("showcase-unique-{file_id}"),
            "is_uploading_completed": true,
            "uploaded_size": size
        }
    })
}

fn make_minithumbnail_obj(file_id: i32, assets: &ShowcaseAssets) -> Option<Value> {
    let asset = assets.get(file_id)?;
    if asset.minithumbnail_jpeg.is_empty() {
        return None;
    }
    Some(json!({
        "@type": "minithumbnail",
        "width": 40,
        "height": 40,
        "data": glib::base64_encode(&asset.minithumbnail_jpeg).as_str()
    }))
}

pub(super) fn make_photo_obj(file_id: i32, assets: &ShowcaseAssets) -> Value {
    let (w, h) = assets
        .get(file_id)
        .map(|a| (a.width, a.height))
        .unwrap_or((640, 480));
    let file = make_file_obj(file_id, assets);
    json!({
        "@type": "photo",
        "has_stickers": false,
        "minithumbnail": make_minithumbnail_obj(file_id, assets),
        "sizes": [
            { "@type": "photoSize", "type": "x", "photo": file, "width": w, "height": h, "progressive_sizes": [] },
            { "@type": "photoSize", "type": "y", "photo": file, "width": w, "height": h, "progressive_sizes": [] }
        ]
    })
}

pub(super) fn make_tgs_sticker(
    id: i64,
    set_id: i64,
    emoji: &str,
    file_id: i32,
    assets: &ShowcaseAssets,
) -> Value {
    json!({
        "@type": "sticker",
        "id": id.to_string(),
        "set_id": set_id.to_string(),
        "width": 512,
        "height": 512,
        "emoji": emoji,
        "format": { "@type": "stickerFormatTgs" },
        "full_type": { "@type": "stickerFullTypeRegular" },
        "sticker": make_file_obj(file_id, assets)
    })
}
