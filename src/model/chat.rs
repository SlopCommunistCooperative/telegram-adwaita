use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::OnceLock;

use glib::subclass::Signal;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::types::MessageId;
use crate::types::UserId;

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "ChatType")]
pub(crate) enum ChatType {
    Private(model::User),
    BasicGroup(model::BasicGroup),
    Supergroup(model::Supergroup),
    Secret(model::SecretChat),
}

impl ChatType {
    pub(crate) fn from_td_object(
        _type: &tdlib::enums::ChatType,
        session: &model::ClientStateSession,
    ) -> Self {
        use tdlib::enums::ChatType::*;

        match _type {
            Private(data) => {
                let user = session.user(data.user_id);
                Self::Private(user)
            }
            BasicGroup(data) => {
                let basic_group = session.basic_group(data.basic_group_id);
                Self::BasicGroup(basic_group)
            }
            Supergroup(data) => {
                let supergroup = session.supergroup(data.supergroup_id);
                Self::Supergroup(supergroup)
            }
            Secret(data) => {
                let secret_chat = session.secret_chat(data.secret_chat_id);
                Self::Secret(secret_chat)
            }
        }
    }

    pub(crate) fn user(&self) -> Option<model::User> {
        Some(match self {
            ChatType::Private(user) => user.to_owned(),
            ChatType::Secret(secret_chat) => secret_chat.user_(),
            _ => return None,
        })
    }

    pub(crate) fn basic_group(&self) -> Option<&model::BasicGroup> {
        Some(match self {
            ChatType::BasicGroup(basic_group) => basic_group,
            _ => return None,
        })
    }

    pub(crate) fn supergroup(&self) -> Option<&model::Supergroup> {
        Some(match self {
            ChatType::Supergroup(supergroup) => supergroup,
            _ => return None,
        })
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::Chat)]
    pub(crate) struct Chat {
        pub(super) messages: RefCell<HashMap<i64, model::Message>>,
        /// Message IDs explicitly deleted by the local user (removed rather than archived).
        pub(super) own_deletions: RefCell<HashSet<MessageId>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) id: Cell<ChatId>,
        #[property(get, set, construct_only)]
        pub(super) chat_type: OnceCell<ChatType>,
        #[property(get)]
        pub(super) block_list: RefCell<Option<model::BoxedBlockList>>,
        #[property(get)]
        pub(super) title: RefCell<String>,
        #[property(get)]
        pub(super) avatar: RefCell<Option<model::Avatar>>,
        #[property(get)]
        pub(super) last_read_outbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) is_marked_as_unread: Cell<bool>,
        #[property(get)]
        pub(super) last_message: RefCell<Option<model::Message>>,
        #[property(get)]
        pub(super) unread_mention_count: Cell<i32>,
        #[property(get)]
        pub(super) unread_count: Cell<i32>,
        #[property(get)]
        pub(super) draft_message: RefCell<Option<model::BoxedDraftMessage>>,
        #[property(get)]
        pub(super) notification_settings: RefCell<model::BoxedChatNotificationSettings>,
        #[property(get = Self::actions)]
        pub(super) actions: OnceCell<model::ChatActionList>,
        #[property(get)]
        pub(super) permissions: RefCell<model::BoxedChatPermissions>,
        /// Id of the message that carries the active reply keyboard (`0` if none)
        #[property(get)]
        pub(super) reply_markup_message_id: Cell<i64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Chat {
        const NAME: &'static str = "Chat";
        type Type = super::Chat;
    }

    impl ObjectImpl for Chat {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("new-message")
                        .param_types([model::Message::static_type()])
                        .build(),
                    Signal::builder("deleted-message")
                        .param_types([model::Message::static_type()])
                        .build(),
                    Signal::builder("pinned-messages-changed").build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl Chat {
        pub(crate) fn actions(&self) -> model::ChatActionList {
            self.actions
                .get_or_init(|| model::ChatActionList::from(&*self.obj()))
                .to_owned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct Chat(ObjectSubclass<imp::Chat>);
}

impl Chat {
    pub(crate) fn new(session: &model::ClientStateSession, td_chat: tdlib::types::Chat) -> Self {
        let obj: Self = glib::Object::builder()
            .property("session", session)
            .property("id", td_chat.id)
            .property(
                "chat-type",
                ChatType::from_td_object(&td_chat.r#type, session),
            )
            .build();

        let imp = obj.imp();

        imp.block_list
            .replace(td_chat.block_list.map(model::BoxedBlockList));
        imp.title.replace(td_chat.title);
        imp.avatar.replace(td_chat.photo.map(model::Avatar::from));
        imp.last_read_outbox_message_id
            .set(td_chat.last_read_outbox_message_id);
        imp.is_marked_as_unread.set(td_chat.is_marked_as_unread);
        imp.last_message.replace(
            td_chat
                .last_message
                .map(|message| obj.upsert_td_message(message)),
        );
        imp.unread_mention_count.set(td_chat.unread_mention_count);
        imp.unread_count.set(td_chat.unread_count);
        imp.draft_message
            .replace(td_chat.draft_message.map(model::BoxedDraftMessage));
        imp.notification_settings
            .replace(model::BoxedChatNotificationSettings(
                td_chat.notification_settings,
            ));
        imp.permissions
            .replace(model::BoxedChatPermissions(td_chat.permissions));
        imp.reply_markup_message_id
            .set(td_chat.reply_markup_message_id);

        obj
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        let imp = self.imp();

        match update {
            ChatAction(update) => {
                self.actions().handle_update(update);
                // TODO: Remove this at some point. Widgets should use the `items-changed` signal
                // for updating their state in the future.
                self.notify_actions();
            }
            ChatDraftMessage(update) => {
                self.set_draft_message(update.draft_message.map(model::BoxedDraftMessage));
            }
            ChatBlockList(update) => {
                self.set_block_list(update.block_list.map(model::BoxedBlockList))
            }
            ChatIsMarkedAsUnread(update) => self.set_marked_as_unread(update.is_marked_as_unread),
            ChatLastMessage(update) => {
                self.set_last_message(update.last_message.map(|m| self.upsert_td_message(m)));
            }
            ChatNotificationSettings(update) => {
                self.set_notification_settings(model::BoxedChatNotificationSettings(
                    update.notification_settings,
                ));
            }
            ChatPermissions(update) => {
                self.set_permissions(model::BoxedChatPermissions(update.permissions))
            }
            ChatPhoto(update) => self.set_avatar(update.photo.map(Into::into)),
            ChatReplyMarkup(update) => {
                self.set_reply_markup_message_id(update.reply_markup_message_id)
            }
            ChatReadInbox(update) => self.set_unread_count(update.unread_count),
            ChatReadOutbox(update) => {
                self.set_last_read_outbox_message_id(update.last_read_outbox_message_id);
            }
            ChatTitle(update) => self.set_title(update.title),
            ChatUnreadMentionCount(update) => {
                self.set_unread_mention_count(update.unread_mention_count)
            }
            DeleteMessages(data) => {
                if !data.from_cache {
                    self.handle_deleted_messages(data.message_ids, data.is_permanent);
                }
            }
            MessageContent(ref data) => {
                if let Some(archive) = self.archive() {
                    archive.update_content(self.id(), data.message_id, data.new_content.clone());
                }
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageEdited(ref data) => {
                if let Some(archive) = self.archive() {
                    archive.set_edit_date(self.id(), data.message_id, data.edit_date);
                }
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageInteractionInfo(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageSendSucceeded(data) => {
                let old_message = imp.messages.borrow_mut().remove(&data.old_message_id);
                let message = self.upsert_td_message(data.message);

                if let Some(old_message) = old_message {
                    self.emit_by_name::<()>("deleted-message", &[&old_message]);
                }
                self.emit_by_name::<()>("new-message", &[&message]);
            }
            NewMessage(data) => {
                let message = self.upsert_td_message(data.message);
                self.emit_by_name::<()>("new-message", &[&message]);
            }
            MessageMentionRead(update) => {
                self.set_unread_mention_count(update.unread_mention_count)
            }
            MessageIsPinned(_) => {
                self.emit_by_name::<()>("pinned-messages-changed", &[]);
            }
            _ => {}
        }
    }

    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    pub(crate) fn is_opened(&self) -> bool {
        self.session()
            .is_some_and(|session| session.is_chat_opened(self.id()))
    }

    pub(crate) fn open_chat(&self) {
        if let Some(session) = self.session() {
            session.open_chat(self.id());
        }
    }

    pub(crate) fn close_chat(&self) {
        if let Some(session) = self.session() {
            session.close_chat(self.id());
        }
        if !self.is_opened() {
            self.evict_old_messages();
        }
    }

    fn evict_old_messages(&self) {
        const HIGH_WATER: usize = 120;
        const RETAIN_COUNT: usize = 100;

        let last_id = self.last_message().map(|m| m.id());
        let mut messages = self.imp().messages.borrow_mut();
        if messages.len() <= HIGH_WATER {
            return;
        }
        let ids: Vec<MessageId> = messages.keys().copied().collect();
        for id in select_evicted_message_ids(ids, HIGH_WATER, RETAIN_COUNT, last_id) {
            messages.remove(&id);
        }
    }

    pub(crate) fn is_blocked(&self) -> bool {
        matches!(
            self.block_list(),
            Some(model::BoxedBlockList(tdlib::enums::BlockList::Main))
        )
    }

    fn set_block_list(&self, block_list: Option<model::BoxedBlockList>) {
        if self.block_list() == block_list {
            return;
        }
        self.imp().block_list.replace(block_list);
        self.notify_block_list();
    }

    fn set_title(&self, title: String) {
        if self.title() == title {
            return;
        }
        self.imp().title.replace(title);
        self.notify_title();
    }

    fn set_avatar(&self, avatar: Option<model::Avatar>) {
        if self.avatar() == avatar {
            return;
        }
        self.imp().avatar.replace(avatar);
        self.notify_avatar();
    }

    fn set_last_read_outbox_message_id(&self, id: MessageId) {
        if self.last_read_outbox_message_id() == id {
            return;
        }
        self.imp().last_read_outbox_message_id.set(id);
        self.notify_last_read_outbox_message_id();
    }

    fn set_marked_as_unread(&self, is_marked_as_unread: bool) {
        if self.is_marked_as_unread() == is_marked_as_unread {
            return;
        }
        self.imp().is_marked_as_unread.set(is_marked_as_unread);
        self.notify_is_marked_as_unread();
    }

    fn set_last_message(&self, last_message: Option<model::Message>) {
        if self.last_message() == last_message {
            return;
        }
        self.imp().last_message.replace(last_message);
        self.notify_last_message();
    }

    fn set_unread_mention_count(&self, unread_mention_count: i32) {
        if self.unread_mention_count() == unread_mention_count {
            return;
        }
        self.imp().unread_mention_count.set(unread_mention_count);
        self.notify_unread_mention_count();
    }

    fn set_reply_markup_message_id(&self, reply_markup_message_id: i64) {
        if self.reply_markup_message_id() == reply_markup_message_id {
            return;
        }
        self.imp()
            .reply_markup_message_id
            .set(reply_markup_message_id);
        self.notify_reply_markup_message_id();
    }

    fn set_unread_count(&self, unread_count: i32) {
        if self.unread_count() == unread_count {
            return;
        }
        self.imp().unread_count.set(unread_count);
        self.notify_unread_count()
    }

    fn set_draft_message(&self, draft_message: Option<model::BoxedDraftMessage>) {
        if self.draft_message() == draft_message {
            return;
        }
        self.imp().draft_message.replace(draft_message);
        self.notify_draft_message();
    }

    fn set_notification_settings(
        &self,
        notification_settings: model::BoxedChatNotificationSettings,
    ) {
        if self.notification_settings() == notification_settings {
            return;
        }
        self.imp()
            .notification_settings
            .replace(notification_settings);
        self.notify_notification_settings();
    }

    pub(crate) fn is_own_chat(&self) -> bool {
        self.chat_type().user() == Some(self.session_().me_())
    }

    fn set_permissions(&self, permissions: model::BoxedChatPermissions) {
        if self.permissions() == permissions {
            return;
        }
        self.imp().permissions.replace(permissions);
        self.notify_permissions();
    }

    pub(crate) fn connect_new_message<F: Fn(&Self, model::Message) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("new-message", true, move |values| {
            let obj = values[0].get().unwrap();
            let message = values[1].get().unwrap();
            f(obj, message);
            None
        })
    }

    pub(crate) fn connect_deleted_message<F: Fn(&Self, model::Message) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("deleted-message", true, move |values| {
            let obj = values[0].get().unwrap();
            let message = values[1].get().unwrap();
            f(obj, message);
            None
        })
    }

    pub(crate) fn connect_pinned_messages_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("pinned-messages-changed", true, move |values| {
            let obj = values.first().and_then(|v| v.get::<Self>().ok())?;
            f(&obj);
            None
        })
    }

    /// Inserts a TDLib message into `imp.messages` or updates the existing live
    /// `model::Message` in place so callers and listeners share one instance.
    pub(crate) fn upsert_td_message(&self, td_msg: tdlib::types::Message) -> model::Message {
        let is_archived = self.maybe_archive_td_message(&td_msg);
        let existing = self.message(td_msg.id);

        if let Some(message) = existing {
            if is_archived {
                message.set_archived(true);
            }
            message.handle_update(tdlib::enums::Update::MessageContent(
                tdlib::types::UpdateMessageContent {
                    chat_id: td_msg.chat_id,
                    message_id: td_msg.id,
                    new_content: td_msg.content,
                },
            ));
            message.handle_update(tdlib::enums::Update::MessageEdited(
                tdlib::types::UpdateMessageEdited {
                    chat_id: td_msg.chat_id,
                    message_id: td_msg.id,
                    edit_date: td_msg.edit_date,
                    reply_markup: td_msg.reply_markup,
                },
            ));
            message.handle_update(tdlib::enums::Update::MessageInteractionInfo(
                tdlib::types::UpdateMessageInteractionInfo {
                    chat_id: td_msg.chat_id,
                    message_id: td_msg.id,
                    interaction_info: td_msg.interaction_info,
                },
            ));
            message
        } else {
            let message_id = td_msg.id;
            let message = model::Message::new(self, td_msg);
            message.set_archived(is_archived);
            self.imp()
                .messages
                .borrow_mut()
                .insert(message_id, message.clone());
            message
        }
    }

    /// Returns the `Message` of the specified id, if present in the cache.
    pub(crate) fn message(&self, id: MessageId) -> Option<model::Message> {
        self.imp().messages.borrow().get(&id).cloned()
    }

    /// Returns the `Message` of the specified id, if present in the cache. Otherwise it
    /// fetches it from the server and then it returns the result.
    pub(crate) async fn fetch_message(
        &self,
        id: MessageId,
    ) -> Result<model::Message, tdlib::types::Error> {
        if let Some(message) = self.message(id) {
            return Ok(message);
        }

        let client_id = self.session_().client_().id();
        let result = tdlib::functions::get_message(self.id(), id, client_id).await;

        result.map(|r| {
            let tdlib::enums::Message::Message(message) = r;
            self.upsert_td_message(message)
        })
    }

    fn collect_loaded_messages(
        &self,
        client_id: i32,
        messages: Vec<Option<tdlib::types::Message>>,
    ) -> Vec<model::Message> {
        messages
            .into_iter()
            .flatten()
            .map(|m| {
                crate::services::file_verifier::verify_message_content(client_id, &m.content);
                self.upsert_td_message(m)
            })
            .collect()
    }

    pub(crate) async fn get_chat_history(
        &self,
        from_id: MessageId,
        limit: i32,
    ) -> Result<Vec<model::Message>, tdlib::types::Error> {
        let client_id = self.session_().client_().id();
        let result =
            tdlib::functions::get_chat_history(self.id(), from_id, 0, limit, false, client_id)
                .await;

        let tdlib::enums::Messages::Messages(data) = result?;
        let loaded_messages = self.collect_loaded_messages(client_id, data.messages);

        Ok(self
            .with_deleted_messages(loaded_messages, None, from_id, 0)
            .await)
    }

    /// Returns the local message archive if enabled and this chat is archivable
    /// (secret chats are never archived).
    pub(crate) fn archive(&self) -> Option<model::MessageArchive> {
        if matches!(self.chat_type(), ChatType::Secret(_)) {
            return None;
        }
        let archive = self.session()?.message_archive();
        archive.is_enabled().then_some(archive)
    }

    fn maybe_archive_td_message(&self, td_message: &tdlib::types::Message) -> bool {
        let is_secret = matches!(self.chat_type(), ChatType::Secret(_));
        if !model::message_archive_is_archivable(td_message, is_secret) {
            return false;
        }
        if let Some(archive) = self.archive() {
            archive.save_message(td_message.clone());
            true
        } else {
            false
        }
    }

    /// Deletes messages in this chat on behalf of the local user. Already-deleted
    /// archived messages are forgotten locally; live messages are deleted via TDLib
    /// and tracked in `own_deletions` so they are removed rather than kept as deleted.
    pub(crate) async fn delete_messages(
        &self,
        ids: Vec<i64>,
        revoke: bool,
    ) -> Result<(), tdlib::types::Error> {
        let (archived, ids): (Vec<i64>, Vec<i64>) = ids
            .into_iter()
            .partition(|id| self.message(*id).is_some_and(|m| m.is_deleted()));
        if !archived.is_empty() {
            self.forget_deleted_messages(archived);
        }
        if ids.is_empty() {
            return Ok(());
        }

        let client_id = self.session_().client_().id();
        self.imp().own_deletions.borrow_mut().extend(&ids);
        let result =
            tdlib::functions::delete_messages(self.id(), ids.clone(), revoke, client_id).await;
        if result.is_err() {
            let mut own = self.imp().own_deletions.borrow_mut();
            for id in &ids {
                own.remove(id);
            }
        }
        result
    }

    /// Removes archived deleted messages from the local SQLite store and chat history.
    pub(crate) fn forget_deleted_messages(&self, ids: Vec<MessageId>) {
        if let Some(session) = self.session() {
            session.message_archive().forget(self.id(), ids.clone());
        }
        let removed: Vec<model::Message> = {
            let mut messages = self.imp().messages.borrow_mut();
            ids.iter().filter_map(|id| messages.remove(id)).collect()
        };
        for message in removed {
            self.emit_by_name::<()>("deleted-message", &[&message]);
        }
    }

    fn handle_deleted_messages(&self, ids: Vec<MessageId>, is_permanent: bool) {
        let (own, others): (Vec<MessageId>, Vec<MessageId>) = {
            let mut own_deletions = self.imp().own_deletions.borrow_mut();
            ids.into_iter().partition(|id| own_deletions.remove(id))
        };

        let archive = self.archive().filter(|_| is_permanent);
        if let Some(archive) = &archive {
            archive.mark_deleted(self.id(), others.clone());
        }
        if let Some(session) = self.session() {
            if !own.is_empty() {
                session.message_archive().forget(self.id(), own.clone());
            }
        }

        let now = glib::DateTime::now_utc()
            .map(|t| t.to_unix())
            .unwrap_or_default();
        let mut removed = Vec::new();
        {
            let mut messages = self.imp().messages.borrow_mut();
            for id in own {
                if let Some(message) = messages.remove(&id) {
                    removed.push(message);
                }
            }
            for id in others {
                let keep = archive.is_some()
                    && messages.get(&id).is_some_and(|m| m.is_archived());
                if keep {
                    if let Some(message) = messages.get(&id) {
                        message.set_deleted_at(now);
                    }
                } else if let Some(message) = messages.remove(&id) {
                    removed.push(message);
                }
            }
        }

        for message in removed {
            self.emit_by_name::<()>("deleted-message", &[&message]);
        }
    }

    async fn with_deleted_messages(
        &self,
        mut messages: Vec<model::Message>,
        forum_topic_id: Option<i32>,
        from_id: MessageId,
        offset: i32,
    ) -> Vec<model::Message> {
        let Some(archive) = self.archive() else {
            return messages;
        };

        let oldest = messages.iter().map(|m| m.id()).min();
        let newest = messages.iter().map(|m| m.id()).max();
        let reaches_newest =
            newest.is_some() && newest == self.last_message().map(|m| m.id());

        let upper = if reaches_newest || (offset >= 0 && from_id == 0) {
            MessageId::MAX
        } else if offset >= 0 {
            from_id - 1
        } else {
            match newest {
                Some(newest) => newest,
                None => return messages,
            }
        };
        let lower = oldest.unwrap_or(MessageId::MIN);

        let deleted = archive
            .deleted_messages(self.id(), forum_topic_id, lower, upper)
            .await;
        if deleted.is_empty() || self.session().is_none() {
            return messages;
        }

        let known: HashSet<MessageId> = messages.iter().map(|m| m.id()).collect();
        for deleted in deleted {
            if known.contains(&deleted.message.id) {
                continue;
            }
            messages.push(self.insert_deleted_message(deleted));
        }
        messages.sort_by_key(|m| std::cmp::Reverse(m.id()));
        messages
    }

    fn insert_deleted_message(&self, deleted: model::DeletedMessage) -> model::Message {
        let message_id = deleted.message.id;
        if let Some(message) = self.message(message_id) {
            message.set_archived(true);
            message.set_deleted_at(deleted.deleted_at);
            return message;
        }

        let message = model::Message::new(self, deleted.message);
        message.set_archived(true);
        message.set_deleted_at(deleted.deleted_at);
        self.imp()
            .messages
            .borrow_mut()
            .insert(message_id, message.clone());
        message
    }

    pub(crate) async fn get_forum_topic_history(
        &self,
        forum_topic_id: i32,
        from_id: MessageId,
        limit: i32,
    ) -> Result<Vec<model::Message>, tdlib::types::Error> {
        let client_id = self.session_().client_().id();
        let result = tdlib::functions::get_forum_topic_history(
            self.id(),
            forum_topic_id,
            from_id,
            0,
            limit,
            client_id,
        )
        .await;

        let tdlib::enums::Messages::Messages(data) = result?;
        let loaded_messages = self.collect_loaded_messages(client_id, data.messages);

        Ok(self
            .with_deleted_messages(loaded_messages, Some(forum_topic_id), from_id, 0)
            .await)
    }

    pub(crate) async fn mark_as_read(&self) -> Result<(), tdlib::types::Error> {
        if let Some(message) = self.last_message() {
            tdlib::functions::view_messages(
                self.id(),
                vec![message.id()],
                None,
                true,
                self.session_().client_().id(),
            )
            .await?;
        }

        tdlib::functions::toggle_chat_is_marked_as_unread(
            self.id(),
            false,
            self.session_().client_().id(),
        )
        .await
    }

    pub(crate) async fn mark_as_unread(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::toggle_chat_is_marked_as_unread(
            self.id(),
            true,
            self.session_().client_().id(),
        )
        .await
    }

    /// Finds the oldest unread message that mentions the current user in this chat
    /// (or in the given forum topic).
    pub(crate) async fn oldest_unread_mention(
        &self,
        topic: Option<tdlib::enums::MessageTopic>,
    ) -> Result<Option<MessageId>, tdlib::types::Error> {
        let data = self
            .search_messages(
                topic,
                String::new(),
                0,
                0,
                100,
                Some(tdlib::enums::SearchMessagesFilter::UnreadMention),
            )
            .await?;

        Ok(data.messages.iter().map(|m| m.id).min())
    }

    fn client_id(&self) -> Result<ClientId, tdlib::types::Error> {
        self.session()
            .map(|s| s.client_().id())
            .ok_or_else(|| tdlib::types::Error {
                code: -1,
                message: "Chat session is no longer available".into(),
            })
    }

    // === Message Pinning ===

    pub(crate) async fn pin_message(
        &self,
        message_id: MessageId,
        disable_notification: bool,
        only_for_self: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::pin_chat_message(
            self.id(),
            message_id,
            disable_notification,
            only_for_self,
            self.client_id()?,
        )
        .await
    }

    pub(crate) async fn unpin_message(
        &self,
        message_id: MessageId,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::unpin_chat_message(self.id(), message_id, self.client_id()?).await
    }

    #[allow(dead_code)]
    pub(crate) async fn unpin_all_messages(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::unpin_all_chat_messages(self.id(), self.client_id()?).await
    }

    // === Reactions ===

    pub(crate) async fn get_available_reactions(
        &self,
        message_id: MessageId,
    ) -> Result<tdlib::types::AvailableReactions, tdlib::types::Error> {
        const REACTION_PICKER_ROW_SIZE: i32 = 8;
        let tdlib::enums::AvailableReactions::AvailableReactions(avail) =
            tdlib::functions::get_message_available_reactions(
                self.id(),
                message_id,
                REACTION_PICKER_ROW_SIZE,
                self.client_id()?,
            )
            .await?;
        Ok(avail)
    }

    pub(crate) async fn add_reaction(
        &self,
        message_id: MessageId,
        reaction: tdlib::enums::ReactionType,
        is_big: bool,
        update_recent: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::add_message_reaction(
            self.id(),
            message_id,
            reaction,
            is_big,
            update_recent,
            self.client_id()?,
        )
        .await
    }

    pub(crate) async fn remove_reaction(
        &self,
        message_id: MessageId,
        reaction: tdlib::enums::ReactionType,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::remove_message_reaction(
            self.id(),
            message_id,
            reaction,
            self.client_id()?,
        )
        .await
    }

    pub(crate) async fn add_pending_paid_reaction(
        &self,
        message_id: MessageId,
        star_count: i64,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::add_pending_paid_message_reaction(
            self.id(),
            message_id,
            star_count.max(1),
            None,
            self.client_id()?,
        )
        .await
    }

    // === Polls ===

    pub(crate) async fn set_poll_answer(
        &self,
        message_id: MessageId,
        option_ids: Vec<i32>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_poll_answer(self.id(), message_id, option_ids, self.client_id()?)
            .await
    }

    pub(crate) async fn stop_poll(&self, message_id: MessageId) -> Result<(), tdlib::types::Error> {
        tdlib::functions::stop_poll(self.id(), message_id, self.client_id()?).await
    }

    // === Read Receipts & Search ===

    pub(crate) async fn mark_messages_viewed(
        &self,
        message_ids: Vec<MessageId>,
        force_read: bool,
    ) -> Result<(), tdlib::types::Error> {
        Self::mark_messages_viewed_for_client(
            self.client_id()?,
            self.id(),
            message_ids,
            force_read,
        )
        .await
    }

    pub(crate) async fn mark_messages_viewed_for_client(
        client_id: ClientId,
        chat_id: ChatId,
        message_ids: Vec<MessageId>,
        force_read: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::view_messages(chat_id, message_ids, None, force_read, client_id).await
    }

    pub(crate) async fn search_messages(
        &self,
        topic_id: Option<tdlib::enums::MessageTopic>,
        query: String,
        from_message_id: MessageId,
        offset: i32,
        limit: i32,
        filter: Option<tdlib::enums::SearchMessagesFilter>,
    ) -> Result<tdlib::types::FoundChatMessages, tdlib::types::Error> {
        let tdlib::enums::FoundChatMessages::FoundChatMessages(found) =
            tdlib::functions::search_chat_messages(
                self.id(),
                topic_id,
                query,
                None,
                from_message_id,
                offset,
                limit,
                filter,
                self.client_id()?,
            )
            .await?;
        Ok(found)
    }

    // === Forum Topics ===

    pub(crate) async fn is_forum(&self) -> Result<bool, tdlib::types::Error> {
        let Some(supergroup) = self.chat_type().supergroup().cloned() else {
            return Ok(false);
        };
        if supergroup.is_channel() {
            return Ok(false);
        }
        let tdlib::enums::Supergroup::Supergroup(sg) =
            tdlib::functions::get_supergroup(supergroup.id(), self.client_id()?).await?;
        Ok(sg.is_forum)
    }

    pub(crate) async fn get_forum_topics(
        &self,
        query: String,
        offset_date: i32,
        offset_message_id: MessageId,
        offset_forum_topic_id: i32,
        limit: i32,
    ) -> Result<tdlib::types::ForumTopics, tdlib::types::Error> {
        let tdlib::enums::ForumTopics::ForumTopics(data) = tdlib::functions::get_forum_topics(
            self.id(),
            query,
            offset_date,
            offset_message_id,
            offset_forum_topic_id,
            limit,
            self.client_id()?,
        )
        .await?;
        Ok(data)
    }

    #[allow(dead_code)]
    pub(crate) async fn create_forum_topic(
        &self,
        name: String,
        icon: tdlib::types::ForumTopicIcon,
    ) -> Result<tdlib::types::ForumTopicInfo, tdlib::types::Error> {
        let tdlib::enums::ForumTopicInfo::ForumTopicInfo(info) =
            tdlib::functions::create_forum_topic(self.id(), name, false, icon, self.client_id()?)
                .await?;
        Ok(info)
    }

    #[allow(dead_code)]
    pub(crate) async fn toggle_forum_topic_is_closed(
        &self,
        forum_topic_id: i32,
        is_closed: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::toggle_forum_topic_is_closed(
            self.id(),
            forum_topic_id,
            is_closed,
            self.client_id()?,
        )
        .await
    }

    // === Quick Text & Bot Sharing ===

    #[allow(dead_code)]
    pub(crate) async fn send_text_content(
        &self,
        topic_id: Option<tdlib::enums::MessageTopic>,
        reply_to: Option<tdlib::enums::InputMessageReplyTo>,
        text: String,
    ) -> Result<tdlib::types::Message, tdlib::types::Error> {
        let content =
            tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text,
                    entities: Vec::new(),
                },
                link_preview_options: None,
                clear_draft: false,
            });
        let tdlib::enums::Message::Message(msg) = tdlib::functions::send_message(
            self.id(),
            topic_id,
            reply_to,
            None,
            content,
            self.client_id()?,
        )
        .await?;
        Ok(msg)
    }

    pub(crate) async fn share_users_with_bot(
        &self,
        message_id: MessageId,
        button_id: i32,
        shared_user_ids: Vec<UserId>,
        only_check: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::share_users_with_bot(
            self.id(),
            message_id,
            button_id,
            shared_user_ids,
            only_check,
            self.client_id()?,
        )
        .await
    }

    pub(crate) async fn share_chat_with_bot(
        &self,
        message_id: MessageId,
        button_id: i32,
        shared_chat_id: ChatId,
        only_check: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::share_chat_with_bot(
            self.id(),
            message_id,
            button_id,
            shared_chat_id,
            only_check,
            self.client_id()?,
        )
        .await
    }

    // === Chat Membership, Lists & Settings ===

    pub(crate) async fn add_to_list(
        &self,
        chat_list: tdlib::enums::ChatList,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::add_chat_to_list(self.id(), chat_list, self.client_id()?).await
    }

    pub(crate) async fn join(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::join_chat(self.id(), self.client_id()?).await
    }

    pub(crate) async fn leave(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::leave_chat(self.id(), self.client_id()?).await
    }

    pub(crate) async fn update_notification_settings(
        &self,
        notification_settings: tdlib::types::ChatNotificationSettings,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_chat_notification_settings(
            self.id(),
            notification_settings,
            self.client_id()?,
        )
        .await
    }

    pub(crate) async fn update_draft_message(
        &self,
        topic_id: Option<tdlib::enums::MessageTopic>,
        draft_message: Option<tdlib::types::DraftMessage>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_chat_draft_message(
            self.id(),
            topic_id,
            draft_message,
            self.client_id()?,
        )
        .await
    }

    // === Messaging, Forwarding & Composer ===

    pub(crate) async fn send_message(
        &self,
        topic_id: Option<tdlib::enums::MessageTopic>,
        reply_to: Option<tdlib::enums::InputMessageReplyTo>,
        content: tdlib::enums::InputMessageContent,
    ) -> Result<tdlib::types::Message, tdlib::types::Error> {
        let tdlib::enums::Message::Message(msg) = tdlib::functions::send_message(
            self.id(),
            topic_id,
            reply_to,
            None,
            content,
            self.client_id()?,
        )
        .await?;
        Ok(msg)
    }

    pub(crate) async fn edit_message_text(
        &self,
        message_id: MessageId,
        input_message_content: tdlib::enums::InputMessageContent,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::edit_message_text(
            self.id(),
            message_id,
            input_message_content,
            self.client_id()?,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn send_chat_action(
        &self,
        topic_id: Option<tdlib::enums::MessageTopic>,
        action: Option<tdlib::enums::ChatAction>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::send_chat_action(self.id(), topic_id, action, self.client_id()?).await
    }

    pub(crate) async fn forward_messages_from(
        &self,
        from_chat_id: ChatId,
        message_ids: Vec<MessageId>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::forward_messages(
            self.id(),
            None,
            from_chat_id,
            message_ids,
            None,
            false,
            false,
            self.client_id()?,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn get_message_link(
        &self,
        message_id: MessageId,
    ) -> Result<String, tdlib::types::Error> {
        let tdlib::enums::MessageLink::MessageLink(msg_link) =
            tdlib::functions::get_message_link(self.id(), message_id, 0, false, false, self.client_id()?)
                .await?;
        Ok(msg_link.link)
    }

    pub(crate) async fn parse_markdown(
        &self,
        text: tdlib::types::FormattedText,
    ) -> Result<tdlib::types::FormattedText, tdlib::types::Error> {
        let tdlib::enums::FormattedText::FormattedText(parsed) =
            tdlib::functions::parse_markdown(text, self.client_id()?).await?;
        Ok(parsed)
    }

    pub(crate) async fn get_markdown_text(
        &self,
        text: tdlib::types::FormattedText,
    ) -> Result<tdlib::types::FormattedText, tdlib::types::Error> {
        let tdlib::enums::FormattedText::FormattedText(markdown) =
            tdlib::functions::get_markdown_text(text, self.client_id()?).await?;
        Ok(markdown)
    }

    // === Interactive Messages & Inline Queries ===

    pub(crate) async fn mark_checklist_tasks_as_done(
        &self,
        message_id: MessageId,
        marked_as_done_task_ids: Vec<i32>,
        marked_as_not_done_task_ids: Vec<i32>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::mark_checklist_tasks_as_done(
            self.id(),
            message_id,
            marked_as_done_task_ids,
            marked_as_not_done_task_ids,
            self.client_id()?,
        )
        .await
    }

    pub(crate) async fn get_callback_query_answer(
        &self,
        message_id: MessageId,
        payload: tdlib::enums::CallbackQueryPayload,
    ) -> Result<tdlib::types::CallbackQueryAnswer, tdlib::types::Error> {
        let tdlib::enums::CallbackQueryAnswer::CallbackQueryAnswer(answer) =
            tdlib::functions::get_callback_query_answer(
                self.id(),
                message_id,
                payload,
                self.client_id()?,
            )
            .await?;
        Ok(answer)
    }

    pub(crate) async fn get_login_url_info(
        &self,
        message_id: MessageId,
        button_id: i64,
    ) -> Result<tdlib::enums::LoginUrlInfo, tdlib::types::Error> {
        tdlib::functions::get_login_url_info(self.id(), message_id, button_id, self.client_id()?)
            .await
    }

    pub(crate) async fn get_login_url(
        &self,
        message_id: MessageId,
        button_id: i64,
        allow_write_access: bool,
    ) -> Result<String, tdlib::types::Error> {
        let tdlib::enums::HttpUrl::HttpUrl(http_url) = tdlib::functions::get_login_url(
            self.id(),
            message_id,
            button_id,
            allow_write_access,
            self.client_id()?,
        )
        .await?;
        Ok(http_url.url)
    }

    pub(crate) async fn get_inline_query_results(
        &self,
        bot_user_id: UserId,
        query: String,
        offset: String,
    ) -> Result<tdlib::types::InlineQueryResults, tdlib::types::Error> {
        let tdlib::enums::InlineQueryResults::InlineQueryResults(results) =
            tdlib::functions::get_inline_query_results(
                bot_user_id,
                self.id(),
                None,
                query,
                offset,
                self.client_id()?,
            )
            .await?;
        Ok(results)
    }

    pub(crate) async fn send_inline_query_result_message(
        &self,
        topic_id: Option<tdlib::enums::MessageTopic>,
        reply_to: Option<tdlib::enums::InputMessageReplyTo>,
        query_id: i64,
        result_id: String,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::send_inline_query_result_message(
            self.id(),
            topic_id,
            reply_to,
            None,
            query_id,
            result_id,
            false,
            self.client_id()?,
        )
        .await
        .map(|_| ())
    }
}

/// Selects cached message IDs to evict when `ids.len() > high_water`.
///
/// Retains the `retain_count` newest messages (largest `MessageId`s) plus
/// `pinned_id` (typically `last_message().id()`), returning the older IDs to drop.
fn select_evicted_message_ids(
    mut ids: Vec<MessageId>,
    high_water: usize,
    retain_count: usize,
    pinned_id: Option<MessageId>,
) -> Vec<MessageId> {
    if ids.len() <= high_water {
        return Vec::new();
    }
    ids.sort_unstable_by(|a, b| b.cmp(a));
    ids.into_iter()
        .skip(retain_count)
        .filter(|id| Some(*id) != pinned_id)
        .collect()
}

impl model::ClientStateSession {
    /// Resolves `id` as a chat, or creates its private chat when `id > 0` refers to a user.
    pub(crate) async fn resolve_or_create_private_chat(
        &self,
        id: ChatId,
    ) -> Result<ChatId, tdlib::types::Error> {
        let client_id = self.client_().id();
        match tdlib::functions::get_chat(id, client_id).await {
            Ok(tdlib::enums::Chat::Chat(data)) => Ok(data.id),
            // Positive ids that aren't chats yet are user ids without a private chat.
            Err(_) if id > 0 => {
                let tdlib::enums::Chat::Chat(data) =
                    tdlib::functions::create_private_chat(id, true, client_id).await?;
                Ok(data.id)
            }
            Err(e) => Err(e),
        }
    }

    pub(crate) async fn create_private_chat(
        &self,
        user_id: UserId,
        force: bool,
    ) -> Result<ChatId, tdlib::types::Error> {
        let tdlib::enums::Chat::Chat(data) =
            tdlib::functions::create_private_chat(user_id, force, self.client_().id()).await?;
        Ok(data.id)
    }

    pub(crate) async fn search_chats(
        &self,
        query: String,
        limit: i32,
    ) -> Result<Vec<ChatId>, tdlib::types::Error> {
        let tdlib::enums::Chats::Chats(data) =
            tdlib::functions::search_chats(query, limit, self.client_().id()).await?;
        Ok(data.chat_ids)
    }

    pub(crate) async fn search_chats_on_server(
        &self,
        query: String,
        limit: i32,
    ) -> Result<Vec<ChatId>, tdlib::types::Error> {
        let tdlib::enums::Chats::Chats(data) =
            tdlib::functions::search_chats_on_server(query, limit, self.client_().id()).await?;
        Ok(data.chat_ids)
    }

    pub(crate) async fn search_contacts(
        &self,
        query: String,
        limit: i32,
    ) -> Result<Vec<UserId>, tdlib::types::Error> {
        let tdlib::enums::Users::Users(data) =
            tdlib::functions::search_contacts(query, limit, self.client_().id()).await?;
        Ok(data.user_ids)
    }

    pub(crate) async fn search_public_chats(
        &self,
        query: String,
    ) -> Result<Vec<ChatId>, tdlib::types::Error> {
        let tdlib::enums::Chats::Chats(data) =
            tdlib::functions::search_public_chats(query, self.client_().id()).await?;
        Ok(data.chat_ids)
    }

    pub(crate) async fn clear_recently_found_chats(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::clear_recently_found_chats(self.client_().id()).await
    }

    pub(crate) async fn add_recently_found_chat(
        &self,
        chat_id: ChatId,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::add_recently_found_chat(chat_id, self.client_().id()).await
    }

    pub(crate) async fn set_message_sender_block_list(
        &self,
        sender_id: tdlib::enums::MessageSender,
        block_list: Option<tdlib::enums::BlockList>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_message_sender_block_list(
            sender_id,
            block_list,
            self.client_().id(),
        )
        .await
    }

    pub(crate) async fn get_user_full_info(
        &self,
        user_id: UserId,
    ) -> Result<tdlib::types::UserFullInfo, tdlib::types::Error> {
        let tdlib::enums::UserFullInfo::UserFullInfo(info) =
            tdlib::functions::get_user_full_info(user_id, self.client_().id()).await?;
        Ok(info)
    }

    pub(crate) async fn send_bot_start_message(
        &self,
        bot_user_id: UserId,
        chat_id: ChatId,
        parameter: String,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::send_bot_start_message(
            bot_user_id,
            chat_id,
            parameter,
            self.client_().id(),
        )
        .await
        .map(|_| ())
    }

    /// Resolves a public `@username` to a private-chat `User`.
    /// Returns `Ok(None)` when no such public chat exists (`code == 400`) or it is not a user.
    pub(crate) async fn resolve_public_bot_user(
        &self,
        username: String,
    ) -> Result<Option<tdlib::types::User>, tdlib::types::Error> {
        let client_id = self.client_().id();
        let td_chat = match tdlib::functions::search_public_chat(username, client_id).await {
            Ok(tdlib::enums::Chat::Chat(chat)) => chat,
            Err(e) if e.code == 400 => return Ok(None),
            Err(e) => return Err(e),
        };
        let tdlib::enums::ChatType::Private(private) = td_chat.r#type else {
            return Ok(None);
        };
        let tdlib::enums::User::User(user) =
            tdlib::functions::get_user(private.user_id, client_id).await?;
        Ok(Some(user))
    }

    // === Mini Apps (Web Apps) ===

    #[allow(dead_code)]
    pub(crate) async fn open_web_app_for_client(
        client_id: ClientId,
        chat_id: ChatId,
        bot_user_id: UserId,
        url: String,
        topic_id: Option<tdlib::enums::MessageTopic>,
        reply_to: Option<tdlib::enums::InputMessageReplyTo>,
        parameters: tdlib::types::WebAppOpenParameters,
    ) -> Result<tdlib::types::WebAppInfo, tdlib::types::Error> {
        let tdlib::enums::WebAppInfo::WebAppInfo(info) = tdlib::functions::open_web_app(
            chat_id,
            bot_user_id,
            url,
            topic_id,
            reply_to,
            parameters,
            client_id,
        )
        .await?;
        Ok(info)
    }

    #[allow(dead_code)]
    pub(crate) async fn get_main_web_app_for_client(
        client_id: ClientId,
        chat_id: ChatId,
        bot_user_id: UserId,
        start_parameter: String,
        parameters: tdlib::types::WebAppOpenParameters,
    ) -> Result<tdlib::types::MainWebApp, tdlib::types::Error> {
        let tdlib::enums::MainWebApp::MainWebApp(app) = tdlib::functions::get_main_web_app(
            chat_id,
            bot_user_id,
            start_parameter,
            parameters,
            client_id,
        )
        .await?;
        Ok(app)
    }

    #[allow(dead_code)]
    pub(crate) async fn get_web_app_url_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
        url: String,
        parameters: tdlib::types::WebAppOpenParameters,
    ) -> Result<String, tdlib::types::Error> {
        let tdlib::enums::HttpUrl::HttpUrl(http_url) =
            tdlib::functions::get_web_app_url(bot_user_id, url, parameters, client_id).await?;
        Ok(http_url.url)
    }

    #[allow(dead_code)]
    pub(crate) async fn get_web_app_link_url_for_client(
        client_id: ClientId,
        chat_id: ChatId,
        bot_user_id: UserId,
        web_app_short_name: String,
        start_parameter: String,
        allow_write_access: bool,
        parameters: tdlib::types::WebAppOpenParameters,
    ) -> Result<String, tdlib::types::Error> {
        let tdlib::enums::HttpUrl::HttpUrl(http_url) = tdlib::functions::get_web_app_link_url(
            chat_id,
            bot_user_id,
            web_app_short_name,
            start_parameter,
            allow_write_access,
            parameters,
            client_id,
        )
        .await?;
        Ok(http_url.url)
    }

    #[allow(dead_code)]
    pub(crate) async fn close_web_app_for_client(
        client_id: ClientId,
        web_app_launch_id: i64,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::close_web_app(web_app_launch_id, client_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn send_web_app_data_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
        button_text: String,
        data: String,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::send_web_app_data(bot_user_id, button_text, data, client_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn send_web_app_custom_request_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
        method: String,
        parameters: String,
    ) -> Result<String, tdlib::types::Error> {
        let tdlib::enums::CustomRequestResult::CustomRequestResult(result) =
            tdlib::functions::send_web_app_custom_request(
                bot_user_id,
                method,
                parameters,
                client_id,
            )
            .await?;
        Ok(result.result)
    }

    #[allow(dead_code)]
    pub(crate) async fn allow_bot_to_send_messages_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::allow_bot_to_send_messages(bot_user_id, client_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn share_phone_number_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::share_phone_number(bot_user_id, client_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn check_web_app_file_download_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
        file_name: String,
        url: String,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::check_web_app_file_download(bot_user_id, file_name, url, client_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn get_attachment_menu_bot_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
    ) -> Result<tdlib::types::AttachmentMenuBot, tdlib::types::Error> {
        let tdlib::enums::AttachmentMenuBot::AttachmentMenuBot(bot) =
            tdlib::functions::get_attachment_menu_bot(bot_user_id, client_id).await?;
        Ok(bot)
    }

    #[allow(dead_code)]
    pub(crate) async fn toggle_bot_is_added_to_attachment_menu_for_client(
        client_id: ClientId,
        bot_user_id: UserId,
        is_added: bool,
        allow_write_access: bool,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::toggle_bot_is_added_to_attachment_menu(
            bot_user_id,
            is_added,
            allow_write_access,
            client_id,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_skips_when_within_high_water() {
        let ids: Vec<MessageId> = (1..=120).collect();
        assert!(select_evicted_message_ids(ids, 120, 100, Some(120)).is_empty());
    }

    #[test]
    fn eviction_keeps_newest_and_pinned_last_message() {
        let ids: Vec<MessageId> = (1..=125).collect();
        let evicted = select_evicted_message_ids(ids, 120, 100, Some(5));
        let evicted_set: HashSet<MessageId> = evicted.into_iter().collect();

        // 100 newest (26..=125) plus pinned id 5 are retained -> 24 evicted (1..=25 except 5).
        assert_eq!(evicted_set.len(), 24);
        assert!(!evicted_set.contains(&5));
        for id in 26..=125 {
            assert!(!evicted_set.contains(&id));
        }
        for id in (1..=25).filter(|&id| id != 5) {
            assert!(evicted_set.contains(&id));
        }
    }
}
