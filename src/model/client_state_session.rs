use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::collections::HashSet;

use glib::clone;
use glib::subclass::prelude::*;
use glib::Properties;
use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;

use crate::config;
use crate::services::file_verifier;
use crate::model;
use crate::types::ChatId;
use crate::types::SecretChatId;
use crate::types::UserId;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ClientStateSession)]
    pub(crate) struct ClientStateSession {
        pub(super) chats: RefCell<HashMap<i64, model::Chat>>,
        pub(super) users: RefCell<HashMap<i64, model::User>>,
        pub(super) basic_groups: RefCell<HashMap<i64, model::BasicGroup>>,
        pub(super) supergroups: RefCell<HashMap<i64, model::Supergroup>>,
        pub(super) secret_chats: RefCell<HashMap<i32, model::SecretChat>>,
        pub(super) opened_chat_ids: RefCell<HashSet<ChatId>>,
        pub(super) downloading_files:
            RefCell<HashMap<i32, Vec<async_channel::Sender<tdlib::types::File>>>>,
        pub(super) single_flight_downloads: RefCell<SingleFlightDownloads>,
        pub(super) message_archive: OnceCell<model::MessageArchive>,
        pub(super) archive_settings: OnceCell<gio::Settings>,
        pub(super) client_id: Cell<i32>,

        #[property(get, set, construct_only)]
        pub(super) client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) me: glib::WeakRef<model::User>,
        #[property(get = Self::main_chat_list)]
        pub(super) main_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::archive_chat_list)]
        pub(super) archive_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::chat_folder_list)]
        pub(super) chat_folder_list: OnceCell<model::ChatFolderList>,
        #[property(get)]
        pub(super) private_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) group_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) channel_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateSession {
        const NAME: &'static str = "ClientStateSession";
        type Type = super::ClientStateSession;
    }

    impl ObjectImpl for ClientStateSession {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();
            if let Some(client) = obj.client() {
                self.client_id.set(client.id());
            }

            utils::spawn(clone!(#[weak] obj, async move {
                let client_id = obj.client_id();
                if client_id == 0 || obj.client().is_none() {
                    return;
                }
                if let Err(e) = tdlib::functions::set_option(
                    "notification_group_count_max".to_string(),
                    Some(tdlib::enums::OptionValue::Integer(tdlib::types::OptionValueInteger {
                        value: 5,
                    })),
                    client_id,
                )
                .await
                {
                    log::warn!(
                        "Error setting the notification_group_count_max option: {:?}",
                        e
                    );
                }

                obj.fetch_chats();
            }));
        }
    }

    impl ClientStateSession {
        /// Returns the main chat list.
        pub(crate) fn main_chat_list(&self) -> model::ChatList {
            self.main_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Main))
                .to_owned()
        }

        /// Returns the list of archived chats.
        pub(crate) fn archive_chat_list(&self) -> model::ChatList {
            self.archive_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Archive))
                .to_owned()
        }

        pub(crate) fn chat_folder_list(&self) -> model::ChatFolderList {
            self.chat_folder_list
                .get_or_init(|| model::ChatFolderList::from(&*self.obj()))
                .to_owned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientStateSession(ObjectSubclass<imp::ClientStateSession>);
}

impl ClientStateSession {
    pub(crate) fn new(client: &model::Client, me: tdlib::types::User) -> Self {
        let obj: Self = glib::Object::builder().property("client", client).build();
        obj.imp().client_id.set(client.id());
        obj.imp().me.set(Some(&obj.upsert_user(me)));
        obj
    }

    pub(crate) fn client_id(&self) -> i32 {
        self.imp().client_id.get()
    }

    pub(crate) fn client_(&self) -> model::Client {
        self.client().unwrap()
    }

    pub(crate) fn me_(&self) -> model::User {
        self.me().unwrap()
    }

    fn active_client_id(&self) -> Result<i32, tdlib::types::Error> {
        let client_id = self.client_id();
        if client_id == 0 || self.client().is_none() {
            Err(tdlib::types::Error {
                code: -1,
                message: "Client session is no longer available".into(),
            })
        } else {
            Ok(client_id)
        }
    }

    /// Returns the local SQLite message archive for this session, initializing it
    /// lazily next to the TDLib database directory and syncing with GSettings.
    pub(crate) fn message_archive(&self) -> model::MessageArchive {
        self.imp()
            .message_archive
            .get_or_init(|| {
                let archive = if let Some(client) = self.client() {
                    let db_dir = client.database_info().0.directory_base_name;
                    let data_dir = client
                        .client_manager()
                        .map(|manager| manager.data_dir())
                        .unwrap_or_else(utils::data_dir);
                    let path = data_dir
                        .join(db_dir)
                        .join("message-archive.sqlite");
                    model::MessageArchive::open(path)
                } else {
                    model::MessageArchive::in_memory()
                };

                if let Some(schema) = gio::SettingsSchemaSource::default()
                    .and_then(|src| src.lookup(config::APP_ID, true))
                {
                    if schema.has_key("keep-deleted-messages") {
                        let settings = gio::Settings::new(config::APP_ID);
                        archive.set_enabled(settings.boolean("keep-deleted-messages"));

                        let retention_days = if schema.has_key("message-archive-retention-days") {
                            settings.int("message-archive-retention-days")
                        } else {
                            90
                        };
                        if retention_days > 0 {
                            archive.prune(retention_days as u32);
                        }

                        let archive_for_cb = archive.clone();
                        settings.connect_changed(Some("keep-deleted-messages"), move |s, _| {
                            archive_for_cb.set_enabled(s.boolean("keep-deleted-messages"));
                        });
                        let _ = self.imp().archive_settings.set(settings);
                    }
                }

                archive
            })
            .clone()
    }

    /// Returns the `model::Chat` of the specified id, if present.
    pub(crate) fn try_chat(&self, id: ChatId) -> Option<model::Chat> {
        self.imp().chats.borrow().get(&id).cloned()
    }

    /// Returns the `model::Chat` of the specified id. Panics if the chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::Chat` exists in the list.
    pub(crate) fn chat(&self, id: ChatId) -> model::Chat {
        self.try_chat(id)
            .expect("Failed to get expected model::Chat")
    }

    pub(crate) fn upsert_user(&self, td_user: tdlib::types::User) -> model::User {
        let client_id = self.client_id();
        if client_id != 0 && self.client().is_some() {
            if let Some(photo) = td_user.profile_photo.as_ref() {
                file_verifier::verify_profile_photo(client_id, photo);
            }
        }

        let mut users = self.imp().users.borrow_mut();

        match users.entry(td_user.id) {
            Entry::Occupied(entry) => {
                let user = entry.get();
                user.update(td_user);
                user.to_owned()
            }
            Entry::Vacant(entry) => {
                let user = model::User::new(self, td_user);
                entry.insert(user.clone());
                user
            }
        }
    }

    /// Returns the `model::User` of the specified id, if present.
    pub(crate) fn try_user(&self, user_id: UserId) -> Option<model::User> {
        self.imp().users.borrow().get(&user_id).cloned()
    }

    /// Returns the `model::User` of the specified id. Panics if the user is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::User` exists in the list.
    pub(crate) fn user(&self, user_id: UserId) -> model::User {
        self.imp().users.borrow().get(&user_id).unwrap().clone()
    }

    /// Returns the `model::BasicGroup` of the specified id. Panics if the basic group is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::BasicGroup` exists in the list.
    pub(crate) fn basic_group(&self, basic_group_id: i64) -> model::BasicGroup {
        self.imp()
            .basic_groups
            .borrow()
            .get(&basic_group_id)
            .expect("Failed to get expected model::BasicGroup")
            .clone()
    }

    /// Returns the `model::Supergroup` of the specified id. Panics if the supergroup is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::Supergroup` exists in the list.
    pub(crate) fn supergroup(&self, supergroup_id: i64) -> model::Supergroup {
        self.imp()
            .supergroups
            .borrow()
            .get(&supergroup_id)
            .expect("Failed to get expected model::Supergroup")
            .clone()
    }

    /// Returns the `model::SecretChat` of the specified id. Panics if the secret chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::SecretChat` exists in the list.
    pub(crate) fn secret_chat(&self, id: SecretChatId) -> model::SecretChat {
        self.imp()
            .secret_chats
            .borrow()
            .get(&id)
            .expect("Failed to get expected model::SecretChat")
            .clone()
    }

    pub(crate) fn fetch_chats(&self) {
        self.archive_chat_list().fetch();
        self.main_chat_list().fetch();
    }

    /// Notifies TDLib that the chat has been opened by the user.
    ///
    /// Tracks currently opened chat IDs so duplicate `openChat` calls are suppressed.
    pub(crate) fn open_chat(&self, chat_id: ChatId) {
        if !self.imp().opened_chat_ids.borrow_mut().insert(chat_id) {
            return;
        }

        let client_id = self.client_id();
        if client_id == 0 || self.client().is_none() {
            self.imp().opened_chat_ids.borrow_mut().remove(&chat_id);
            return;
        }
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::open_chat(chat_id, client_id).await {
                log::warn!("Failed to open chat {chat_id}: {e:?}");
            }
        });
    }

    /// Notifies TDLib that the chat has been closed by the user.
    ///
    /// Only sends `closeChat` if `chat_id` was previously marked open, preventing double-closes.
    pub(crate) fn close_chat(&self, chat_id: ChatId) {
        if !self.imp().opened_chat_ids.borrow_mut().remove(&chat_id) {
            return;
        }

        let client_id = self.client_id();
        if client_id == 0 || self.client().is_none() {
            return;
        }
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::close_chat(chat_id, client_id).await {
                log::warn!("Failed to close chat {chat_id}: {e:?}");
            }
        });
    }

    #[allow(dead_code)]
    pub(crate) fn is_chat_opened(&self, chat_id: ChatId) -> bool {
        self.imp().opened_chat_ids.borrow().contains(&chat_id)
    }

    /// Fetches the contacts of the user.
    pub(crate) async fn fetch_contacts(&self) -> Result<Vec<model::User>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let result = tdlib::functions::get_contacts(client_id).await;

        result.map(|data| {
            let tdlib::enums::Users::Users(users) = data;
            users.user_ids.into_iter().map(|id| self.user(id)).collect()
        })
    }

    fn set_private_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.private_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .private_chats_notification_settings
            .replace(settings);
        self.notify_private_chats_notification_settings();
    }

    fn set_group_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.group_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .group_chats_notification_settings
            .replace(settings);
        self.notify_group_chats_notification_settings();
    }

    fn set_channel_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.channel_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .channel_chats_notification_settings
            .replace(settings);
        self.notify_channel_chats_notification_settings();
    }

    /// Downloads a file of the specified id at default thumbnail priority (16).
    /// This will only return when the file downloading has completed or has failed.
    ///
    /// Concurrency is bounded globally so bulk UI loads (e.g. sticker/emoji pickers)
    /// cannot exhaust Linux file descriptors (`EMFILE`) in TDLib's `FileManager`,
    /// and concurrent requests for the same `file_id` are deduplicated onto a single
    /// permit and TDLib download.
    pub(crate) async fn download_file(
        &self,
        file_id: i32,
    ) -> Result<tdlib::types::File, tdlib::types::Error> {
        self.download_file_with_priority(file_id, 16).await
    }

    /// Downloads a file of the specified id with an explicit TDLib priority (clamped
    /// to `1..=32`, e.g. `32` immediate, `24` visible sticker/emoji, `16` thumbnail,
    /// `8` background).
    ///
    /// Concurrent callers for the same `file_id` coalesce onto a single `DownloadPermit`
    /// and TDLib download (only boosting priority via a non-blocking RPC if a new
    /// waiter requests a higher priority). If all awaiting callers drop before
    /// completion, the download is cancelled and its permit is released immediately.
    pub(crate) async fn download_file_with_priority(
        &self,
        file_id: i32,
        priority: i32,
    ) -> Result<tdlib::types::File, tdlib::types::Error> {
        let client_id = self.active_client_id()?;

        let (request_id, rx) = match self
            .imp()
            .single_flight_downloads
            .borrow_mut()
            .enqueue(file_id, priority)
        {
            EnqueueOutcome::Started {
                request_id,
                priority: initial_priority,
                rx,
                abort_reg,
            } => {
                let weak_session = self.downgrade();
                utils::spawn(async move {
                    let work = async move {
                        let _permit = DownloadPermit::acquire().await;
                        let effective_priority = weak_session
                            .upgrade()
                            .and_then(|s| {
                                s.imp()
                                    .single_flight_downloads
                                    .borrow()
                                    .active_priority(file_id, request_id)
                            })
                            .unwrap_or(initial_priority);

                        let result = tdlib::functions::download_file(
                            file_id,
                            effective_priority,
                            0,
                            0,
                            true,
                            client_id,
                        )
                        .await
                        .map(|data| {
                            let tdlib::enums::File::File(file) = data;
                            file_verifier::verify_td_file(client_id, &file);
                            file
                        });

                        if let Some(session) = weak_session.upgrade() {
                            let subscribers = session
                                .imp()
                                .single_flight_downloads
                                .borrow_mut()
                                .finish(file_id, request_id);
                            for tx in subscribers {
                                let _ = tx.try_send(result.clone());
                            }
                        }
                    };
                    let _ = futures::future::Abortable::new(work, abort_reg).await;
                });
                (request_id, rx)
            }
            EnqueueOutcome::Coalesced {
                request_id,
                boost_priority,
                rx,
            } => {
                if let Some(new_priority) = boost_priority {
                    utils::spawn(async move {
                        let _ = tdlib::functions::download_file(
                            file_id,
                            new_priority,
                            0,
                            0,
                            false,
                            client_id,
                        )
                        .await;
                    });
                }
                (request_id, rx)
            }
        };

        let mut guard = DownloadWaiterGuard {
            session: self.downgrade(),
            file_id,
            request_id,
            disarmed: false,
        };

        let res = rx.recv().await.unwrap_or_else(|_| {
            Err(tdlib::types::Error {
                code: -1,
                message: "File download cancelled".into(),
            })
        });
        guard.disarmed = true;
        res
    }

    /// Downloads a file of the specified id and calls a closure every time there's an update
    /// about the progress or when the download has completed.
    pub(crate) fn download_file_with_updates<F: Fn(tdlib::types::File) + 'static>(
        &self,
        file_id: i32,
        f: F,
    ) {
        let (sender, receiver) = async_channel::unbounded::<tdlib::types::File>();

        glib::spawn_future_local(async move {
            while let Ok(file) = receiver.recv().await {
                let is_active = file.local.is_downloading_active;
                f(file);
                if !is_active {
                    break;
                }
            }
        });

        let client_id = self.client_id();
        if client_id == 0 || self.client().is_none() {
            return;
        }

        let mut downloading_files = self.imp().downloading_files.borrow_mut();
        match downloading_files.entry(file_id) {
            Entry::Occupied(mut entry) => {
                entry.get_mut().push(sender);
            }
            Entry::Vacant(entry) => {
                entry.insert(vec![sender]);

                utils::spawn(clone!(#[weak(rename_to = obj)] self, async move {
                    let result = tdlib::functions::download_file(file_id, 5, 0, 0, false, client_id).await;
                    match result {
                        Ok(tdlib::enums::File::File(file)) => {
                            obj.handle_file_update(file);
                        }
                        Err(e) => {
                            log::warn!("Error downloading a file: {:?}", e);
                            obj.imp().downloading_files.borrow_mut().remove(&file_id);
                        }
                    }
                }));
            }
        }
    }

    pub(crate) fn cancel_download_file(&self, file_id: i32) {
        let client_id = self.client_id();
        if client_id == 0 || self.client().is_none() {
            return;
        }
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::cancel_download_file(file_id, false, client_id).await
            {
                log::warn!("Error canceling a file: {:?}", e);
            }
        });
    }

    // === Stickers, Custom Emoji & Saved Animations ===

    pub(crate) async fn get_custom_emoji_stickers(
        &self,
        custom_emoji_ids: Vec<i64>,
    ) -> Result<Vec<tdlib::types::Sticker>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::Stickers::Stickers(data) =
            tdlib::functions::get_custom_emoji_stickers(custom_emoji_ids, client_id).await?;
        Ok(data.stickers)
    }

    pub(crate) async fn search_stickers(
        &self,
        sticker_type: tdlib::enums::StickerType,
        emojis: String,
        query: String,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<tdlib::types::Sticker>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let lang_codes = user_input_language_codes();
        let tdlib::enums::Stickers::Stickers(data) = tdlib::functions::search_stickers(
            sticker_type,
            emojis,
            query,
            lang_codes,
            offset,
            limit,
            client_id,
        )
        .await?;
        Ok(data.stickers)
    }

    pub(crate) async fn get_emoji_reaction(
        &self,
        emoji: String,
    ) -> Result<tdlib::types::EmojiReaction, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::EmojiReaction::EmojiReaction(reaction) =
            tdlib::functions::get_emoji_reaction(emoji, client_id).await?;
        Ok(reaction)
    }

    pub(crate) async fn get_sticker_set(
        &self,
        set_id: i64,
    ) -> Result<tdlib::types::StickerSet, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::StickerSet::StickerSet(set) =
            tdlib::functions::get_sticker_set(set_id, client_id).await?;
        Ok(set)
    }

    pub(crate) async fn change_sticker_set(
        &self,
        set_id: i64,
        is_installed: bool,
        is_archived: bool,
    ) -> Result<(), tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        tdlib::functions::change_sticker_set(set_id, is_installed, is_archived, client_id).await
    }

    pub(crate) async fn search_emojis(
        &self,
        query: String,
    ) -> Result<Vec<tdlib::types::EmojiKeyword>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::EmojiKeywords::EmojiKeywords(data) =
            tdlib::functions::search_emojis(query, user_input_language_codes(), client_id).await?;
        Ok(data.emoji_keywords)
    }

    pub(crate) async fn get_emoji_categories(
        &self,
        category_type: Option<tdlib::enums::EmojiCategoryType>,
    ) -> Result<Vec<tdlib::types::EmojiCategory>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::EmojiCategories::EmojiCategories(data) =
            tdlib::functions::get_emoji_categories(category_type, client_id).await?;
        Ok(data.categories)
    }

    pub(crate) async fn get_installed_sticker_sets(
        &self,
        sticker_type: tdlib::enums::StickerType,
    ) -> Result<Vec<tdlib::types::StickerSetInfo>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::StickerSets::StickerSets(data) =
            tdlib::functions::get_installed_sticker_sets(sticker_type, client_id).await?;
        Ok(data.sets)
    }

    pub(crate) async fn get_trending_sticker_sets(
        &self,
        sticker_type: tdlib::enums::StickerType,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<tdlib::types::StickerSetInfo>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::TrendingStickerSets::TrendingStickerSets(data) =
            tdlib::functions::get_trending_sticker_sets(sticker_type, offset, limit, client_id)
                .await?;
        Ok(data.sets)
    }

    pub(crate) async fn get_favorite_stickers(
        &self,
    ) -> Result<Vec<tdlib::types::Sticker>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::Stickers::Stickers(data) =
            tdlib::functions::get_favorite_stickers(client_id).await?;
        Ok(data.stickers)
    }

    pub(crate) async fn get_recent_stickers(
        &self,
        is_attached: bool,
    ) -> Result<Vec<tdlib::types::Sticker>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::Stickers::Stickers(data) =
            tdlib::functions::get_recent_stickers(is_attached, client_id).await?;
        Ok(data.stickers)
    }

    pub(crate) async fn get_saved_animations(
        &self,
    ) -> Result<Vec<tdlib::types::Animation>, tdlib::types::Error> {
        let client_id = self.active_client_id()?;
        let tdlib::enums::Animations::Animations(data) =
            tdlib::functions::get_saved_animations(client_id).await?;
        Ok(data.animations)
    }

    fn handle_chat_position_update(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        use tdlib::enums::ChatList::*;

        match &position.list {
            Main => {
                self.main_chat_list().update_chat_position(chat, position);
            }
            Archive => {
                self.archive_chat_list()
                    .update_chat_position(chat, position);
            }
            Folder(data) => {
                if position.order == 0 {
                    if let Some(folder) = self.chat_folder_list().get_existing(data.chat_folder_id)
                    {
                        folder.update_chat_position(chat, position);
                    }
                } else {
                    self.chat_folder_list()
                        .get_or_create(data.chat_folder_id)
                        .update_chat_position(chat, position);
                }
            }
        }
    }

    fn handle_file_update(&self, file: tdlib::types::File) {
        let client_id = self.client_id();
        if client_id != 0 && self.client().is_some() {
            file_verifier::verify_td_file(client_id, &file);
        }

        let mut downloading_files = self.imp().downloading_files.borrow_mut();
        if let Entry::Occupied(mut entry) = downloading_files.entry(file.id) {
            // Keep only live subscribers that accepted the update; dropped receivers
            // close the channel and `try_send` returns `Err(TrySendError::Closed)` without panicking.
            entry
                .get_mut()
                .retain(|sender| !sender.is_closed() && sender.try_send(file.clone()).is_ok());

            if !file.local.is_downloading_active || entry.get().is_empty() {
                entry.remove();
            }
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        match update {
            NewChat(data) => {
                if let (Some(client), Some(photo)) = (self.client(), data.chat.photo.as_ref()) {
                    file_verifier::verify_chat_photo(client.id(), photo);
                }
                let positions = data.chat.positions.clone();
                let chat = model::Chat::new(self, data.chat);
                self.imp().chats.borrow_mut().insert(chat.id(), chat.clone());
                for position in &positions {
                    self.handle_chat_position_update(&chat, position);
                }
            }
            ChatTitle(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatPhoto(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatPermissions(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatLastMessage(ref data) => {
                let chat = self.chat(data.chat_id);
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatPosition(ref data) => {
                self.handle_chat_position_update(&self.chat(data.chat_id), &data.position)
            }
            ChatReplyMarkup(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatReadInbox(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatReadOutbox(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatDraftMessage(ref data) => {
                let chat = self.chat(data.chat_id);
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatFolders(_) => self.chat_folder_list().handle_update(update),
            ChatNotificationSettings(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatUnreadMentionCount(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatBlockList(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatIsMarkedAsUnread(ref data) => self.chat(data.chat_id).handle_update(update),
            DeleteMessages(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatAction(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageContent(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageEdited(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageInteractionInfo(ref data) => {
                if let Some(chat) = self.try_chat(data.chat_id) {
                    chat.handle_update(update);
                }
            }
            MessageIsPinned(ref data) => {
                if let Some(chat) = self.try_chat(data.chat_id) {
                    chat.handle_update(update);
                }
            }
            MessageMentionRead(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageSendSucceeded(ref data) => self.chat(data.message.chat_id).handle_update(update),
            NewMessage(ref data) => {
                if let Some(client) = self.client() {
                    file_verifier::verify_message_content(client.id(), &data.message.content);
                }
                self.chat(data.message.chat_id).handle_update(update);
            }
            BasicGroup(data) => {
                let mut basic_groups = self.imp().basic_groups.borrow_mut();
                match basic_groups.entry(data.basic_group.id) {
                    Entry::Occupied(entry) => entry.get().update(data.basic_group),
                    Entry::Vacant(entry) => {
                        entry.insert(model::BasicGroup::from(data.basic_group));
                    }
                }
            }
            File(update) => {
                self.handle_file_update(update.file);
            }
            ScopeNotificationSettings(update) => {
                use tdlib::enums::NotificationSettingsScope::*;

                let settings = model::BoxedScopeNotificationSettings(update.notification_settings);
                match update.scope {
                    PrivateChats => {
                        self.set_private_chats_notification_settings(settings);
                    }
                    GroupChats => {
                        self.set_group_chats_notification_settings(settings);
                    }
                    ChannelChats => {
                        self.set_channel_chats_notification_settings(settings);
                    }
                }
            }
            SecretChat(data) => {
                let mut secret_chats = self.imp().secret_chats.borrow_mut();
                match secret_chats.entry(data.secret_chat.id) {
                    Entry::Occupied(entry) => entry.get().update(data.secret_chat),
                    Entry::Vacant(entry) => {
                        entry.insert(model::SecretChat::new(
                            self.user(data.secret_chat.user_id),
                            data.secret_chat,
                        ));
                    }
                }
            }
            Supergroup(data) => {
                let mut supergroups = self.imp().supergroups.borrow_mut();
                match supergroups.entry(data.supergroup.id) {
                    Entry::Occupied(entry) => entry.get().update(data.supergroup),
                    Entry::Vacant(entry) => {
                        entry.insert(model::Supergroup::from(data.supergroup));
                    }
                }
            }
            UnreadChatCount(data) => {
                use tdlib::enums::ChatList::*;

                match data.chat_list {
                    Main => {
                        self.main_chat_list()
                            .update_unread_chat_counts(data.unread_count, data.unread_unmuted_count);
                    }
                    Archive => {
                        self.archive_chat_list()
                            .update_unread_chat_counts(data.unread_count, data.unread_unmuted_count);
                    }
                    Folder(data_) => {
                        self.chat_folder_list().update_folder_unread_chat_counts(
                            data_.chat_folder_id,
                            data.unread_count,
                            data.unread_unmuted_count,
                        );
                    }
                }
            }
            UnreadMessageCount(data) => {
                use tdlib::enums::ChatList::*;

                match data.chat_list {
                    Main => {
                        self.main_chat_list().update_unread_message_counts(
                            data.unread_count,
                            data.unread_unmuted_count,
                        );
                    }
                    Archive => {
                        self.archive_chat_list().update_unread_message_counts(
                            data.unread_count,
                            data.unread_unmuted_count,
                        );
                    }
                    Folder(data_) => {
                        self.chat_folder_list().update_folder_unread_message_counts(
                            data_.chat_folder_id,
                            data.unread_count,
                            data.unread_unmuted_count,
                        );
                    }
                }
            }
            User(data) => {
                self.upsert_user(data.user);
            }
            UserStatus(data) => {
                self.user(data.user_id).update_status(data.status);
            }
            _ => {}
        }
    }
}

const MAX_CONCURRENT_DOWNLOADS: usize = 16;

fn user_input_language_codes() -> Vec<String> {
    let mut codes = Vec::new();
    for name in glib::language_names() {
        let code = name
            .split(['.', '@', '_', '-'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if code.len() == 2 && code != "c" && !codes.contains(&code) {
            codes.push(code);
        }
    }
    if !codes.iter().any(|c| c == "en") {
        codes.push("en".to_string());
    }
    codes
}

struct DownloadPermit;

impl DownloadPermit {
    fn pool() -> &'static (async_channel::Sender<()>, async_channel::Receiver<()>) {
        static POOL: std::sync::OnceLock<(async_channel::Sender<()>, async_channel::Receiver<()>)> =
            std::sync::OnceLock::new();
        POOL.get_or_init(|| {
            let (tx, rx) = async_channel::bounded(MAX_CONCURRENT_DOWNLOADS);
            for _ in 0..MAX_CONCURRENT_DOWNLOADS {
                let _ = tx.try_send(());
            }
            (tx, rx)
        })
    }

    async fn acquire() -> Self {
        let _ = Self::pool().1.recv().await;
        Self
    }
}

impl Drop for DownloadPermit {
    fn drop(&mut self) {
        let _ = Self::pool().0.try_send(());
    }
}

type DownloadWaiterTx = async_channel::Sender<Result<tdlib::types::File, tdlib::types::Error>>;

#[derive(Debug)]
struct InFlightDownload {
    request_id: u64,
    max_priority: i32,
    waiters: usize,
    subscribers: Vec<DownloadWaiterTx>,
    abort_handle: futures::future::AbortHandle,
}

enum EnqueueOutcome {
    Started {
        request_id: u64,
        priority: i32,
        rx: async_channel::Receiver<Result<tdlib::types::File, tdlib::types::Error>>,
        abort_reg: futures::future::AbortRegistration,
    },
    Coalesced {
        request_id: u64,
        boost_priority: Option<i32>,
        rx: async_channel::Receiver<Result<tdlib::types::File, tdlib::types::Error>>,
    },
}

#[derive(Debug, Default)]
pub(super) struct SingleFlightDownloads {
    next_request_id: u64,
    entries: HashMap<i32, InFlightDownload>,
}

impl SingleFlightDownloads {
    fn enqueue(&mut self, file_id: i32, priority: i32) -> EnqueueOutcome {
        let priority = priority.clamp(1, 32);
        let (tx, rx) = async_channel::bounded(1);
        match self.entries.entry(file_id) {
            Entry::Occupied(mut entry) => {
                let state = entry.get_mut();
                state.waiters += 1;
                state.subscribers.push(tx);
                let boost_priority = if priority > state.max_priority {
                    state.max_priority = priority;
                    Some(priority)
                } else {
                    None
                };
                EnqueueOutcome::Coalesced {
                    request_id: state.request_id,
                    boost_priority,
                    rx,
                }
            }
            Entry::Vacant(entry) => {
                self.next_request_id = self.next_request_id.wrapping_add(1);
                let request_id = self.next_request_id;
                let (abort_handle, abort_reg) = futures::future::AbortHandle::new_pair();
                entry.insert(InFlightDownload {
                    request_id,
                    max_priority: priority,
                    waiters: 1,
                    subscribers: vec![tx],
                    abort_handle,
                });
                EnqueueOutcome::Started {
                    request_id,
                    priority,
                    rx,
                    abort_reg,
                }
            }
        }
    }

    fn active_priority(&self, file_id: i32, request_id: u64) -> Option<i32> {
        self.entries
            .get(&file_id)
            .filter(|entry| entry.request_id == request_id)
            .map(|entry| entry.max_priority)
    }

    fn finish(&mut self, file_id: i32, request_id: u64) -> Vec<DownloadWaiterTx> {
        match self.entries.entry(file_id) {
            Entry::Occupied(entry) if entry.get().request_id == request_id => {
                entry.remove().subscribers
            }
            _ => Vec::new(),
        }
    }

    fn drop_waiter(&mut self, file_id: i32, request_id: u64) -> bool {
        match self.entries.entry(file_id) {
            Entry::Occupied(mut entry) if entry.get().request_id == request_id => {
                let state = entry.get_mut();
                state.waiters = state.waiters.saturating_sub(1);
                if state.waiters == 0 {
                    let removed = entry.remove();
                    removed.abort_handle.abort();
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

struct DownloadWaiterGuard {
    session: glib::WeakRef<ClientStateSession>,
    file_id: i32,
    request_id: u64,
    disarmed: bool,
}

impl Drop for DownloadWaiterGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let Some(session) = self.session.upgrade() else {
            return;
        };
        if session
            .imp()
            .single_flight_downloads
            .borrow_mut()
            .drop_waiter(self.file_id, self.request_id)
        {
            session.cancel_download_file(self.file_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_flight_coalesces_clamps_priority_and_cancels_when_last_waiter_drops() {
        let mut table = SingleFlightDownloads::default();

        // First waiter clamps priority 0 -> 1 and starts a new flight
        let (req1, rx1, _abort_reg) = match table.enqueue(42, 0) {
            EnqueueOutcome::Started {
                request_id,
                priority,
                rx,
                abort_reg,
            } => {
                assert_eq!(priority, 1);
                (request_id, rx, abort_reg)
            }
            EnqueueOutcome::Coalesced { .. } => panic!("expected Started"),
        };
        assert_eq!(table.active_priority(42, req1), Some(1));

        // Second waiter with lower/equal priority coalesces without boost
        let (req2, rx2) = match table.enqueue(42, 1) {
            EnqueueOutcome::Coalesced {
                request_id,
                boost_priority,
                rx,
            } => {
                assert_eq!(request_id, req1);
                assert_eq!(boost_priority, None);
                (request_id, rx)
            }
            EnqueueOutcome::Started { .. } => panic!("expected Coalesced"),
        };

        // Third waiter with priority 99 clamps to 32 and triggers a priority boost
        let (req3, rx3) = match table.enqueue(42, 99) {
            EnqueueOutcome::Coalesced {
                request_id,
                boost_priority,
                rx,
            } => {
                assert_eq!(request_id, req1);
                assert_eq!(boost_priority, Some(32));
                (request_id, rx)
            }
            EnqueueOutcome::Started { .. } => panic!("expected Coalesced"),
        };
        assert_eq!(table.active_priority(42, req1), Some(32));

        // Dropping 2 of 3 waiters does NOT cancel
        assert!(!table.drop_waiter(42, req1));
        assert!(!table.drop_waiter(42, req2));
        assert_eq!(table.active_priority(42, req1), Some(32));

        // Dropping the last waiter aborts and removes the entry
        assert!(table.drop_waiter(42, req3));
        assert_eq!(table.active_priority(42, req1), None);
        drop((rx1, rx2, rx3));

        // A new request after cancellation gets a fresh request_id
        match table.enqueue(42, 24) {
            EnqueueOutcome::Started {
                request_id,
                priority,
                ..
            } => {
                assert_ne!(request_id, req1);
                assert_eq!(priority, 24);
            }
            EnqueueOutcome::Coalesced { .. } => panic!("expected fresh Started flight"),
        }
    }
}
