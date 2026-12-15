use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::subclass::Signal;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::expressions;
use crate::model;
use crate::types::MessageSenderId;
use crate::utils;

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "MessageSender")]
pub(crate) enum MessageSender {
    User(model::User),
    Chat(model::Chat),
}

impl MessageSender {
    pub(crate) fn new(
        session: &model::ClientStateSession,
        sender: &tdlib::enums::MessageSender,
    ) -> Self {
        use tdlib::enums::MessageSender::*;

        match sender {
            User(data) => Self::User(session.user(data.user_id)),
            Chat(data) => Self::Chat(session.chat(data.chat_id)),
        }
    }

    pub(crate) fn as_user(&self) -> Option<&model::User> {
        match self {
            Self::User(user) => Some(user),
            _ => None,
        }
    }

    pub(crate) fn id(&self) -> MessageSenderId {
        match self {
            Self::User(user) => user.id(),
            Self::Chat(chat) => chat.id(),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::Message)]
    pub(crate) struct Message {
        #[property(get, set, construct_only)]
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i64>,
        #[property(get, set, construct_only)]
        pub(super) sender: OnceCell<MessageSender>,
        pub(super) properties_fetched: Cell<bool>,
        pub(super) properties_fetching: Cell<bool>,
        #[property(get, set, construct_only)]
        pub(super) is_outgoing: OnceCell<bool>,
        #[property(get)]
        pub(super) can_be_edited: Cell<bool>,
        #[property(get)]
        pub(super) can_be_deleted_only_for_self: Cell<bool>,
        #[property(get)]
        pub(super) can_be_deleted_for_all_users: Cell<bool>,
        pub(super) can_be_forwarded: Cell<bool>,
        pub(super) can_be_pinned: Cell<bool>,
        pub(super) can_get_link: Cell<bool>,
        pub(super) forum_topic_id: Cell<Option<i32>>,
        pub(super) media_album_id: Cell<i64>,
        /// Inline / reply keyboard attached to the message (updated on `Update::MessageEdited`)
        pub(super) reply_markup: RefCell<Option<tdlib::enums::ReplyMarkup>>,
        /// The bot through which the message was sent (`0` if none)
        pub(super) via_bot_user_id: Cell<i64>,
        #[property(get, set, construct_only)]
        pub(super) sending_state: OnceCell<Option<model::BoxedMessageSendingState>>,
        #[property(get, set, construct_only)]
        pub(super) date: OnceCell<i32>,
        #[property(get, set, construct_only)]
        pub(super) interaction_info: OnceCell<model::MessageInteractionInfo>,
        #[property(get, set, construct_only)]
        pub(super) forward_info: OnceCell<Option<model::MessageForwardInfo>>,
        #[property(get, set, construct_only)]
        pub(super) reply_to: OnceCell<Option<model::BoxedMessageReplyTo>>,
        #[property(get)]
        pub(super) content: RefCell<model::BoxedMessageContent>,
        #[property(get)]
        pub(super) is_edited: Cell<bool>,
        /// Unix timestamp when this message was deleted remotely (0 if not deleted)
        #[property(get)]
        pub(super) deleted_at: Cell<i64>,
        /// Whether this message was archived in the local SQLite store
        pub(super) is_archived: Cell<bool>,
        /// Cached Pango markup for the message text / caption (invalidated on `Update::MessageContent`)
        pub(super) cached_markup: RefCell<Option<String>>,
        /// Cached Pango markups for structured message types (poll / checklist), invalidated on `set_content`
        pub(super) cached_extra_markup: RefCell<Option<CachedExtraMarkup>>,
        /// Cached localized timestamp strings indexed by time-format mode (`0=system`, `1=24h`, `2=12h`)
        pub(super) cached_times: [OnceCell<String>; 3],
    }

    #[derive(Debug, Clone)]
    pub(super) enum CachedExtraMarkup {
        Poll {
            question: String,
            explanation: String,
            options: Vec<String>,
        },
        Checklist {
            title: String,
            tasks: Vec<String>,
        },
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Message {
        const NAME: &'static str = "Message";
        type Type = super::Message;
    }

    impl ObjectImpl for Message {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("reply-markup-changed").build()])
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
}

glib::wrapper! {
    pub(crate) struct Message(ObjectSubclass<imp::Message>);
}

impl Message {
    pub(crate) fn new(chat: &model::Chat, td_message: tdlib::types::Message) -> Self {
        let obj: Self = glib::Object::builder()
            .property("chat", chat)
            .property("id", td_message.id)
            .property(
                "sender",
                model::MessageSender::new(&chat.session_(), &td_message.sender_id),
            )
            .property("is-outgoing", td_message.is_outgoing)
            .property(
                "sending-state",
                td_message
                    .sending_state
                    .map(model::BoxedMessageSendingState),
            )
            .property("date", td_message.date)
            .property(
                "interaction-info",
                model::MessageInteractionInfo::from(td_message.interaction_info),
            )
            .property(
                "forward-info",
                td_message
                    .forward_info
                    .map(|forward_info| model::MessageForwardInfo::new(chat, forward_info)),
            )
            .property(
                "reply-to",
                td_message.reply_to.map(model::BoxedMessageReplyTo),
            )
            .build();

        let imp = obj.imp();

        imp.content
            .replace(model::BoxedMessageContent(td_message.content));
        imp.is_edited.set(td_message.edit_date > 0);
        imp.forum_topic_id.set(match td_message.topic_id {
            Some(tdlib::enums::MessageTopic::Forum(topic)) => Some(topic.forum_topic_id),
            _ => None,
        });
        imp.media_album_id.set(td_message.media_album_id);
        imp.reply_markup.replace(td_message.reply_markup);
        imp.via_bot_user_id.set(td_message.via_bot_user_id);

        obj
    }

    /// The reply markup (inline keyboard, reply keyboard, ...) attached to this message.
    pub(crate) fn reply_markup(&self) -> Option<tdlib::enums::ReplyMarkup> {
        self.imp().reply_markup.borrow().clone()
    }

    /// Returns `true` if the message carries an inline keyboard.
    pub(crate) fn has_inline_keyboard(&self) -> bool {
        matches!(
            &*self.imp().reply_markup.borrow(),
            Some(tdlib::enums::ReplyMarkup::InlineKeyboard(_))
        )
    }

    /// The id of the bot that sent this message on behalf of a user (`0` if none).
    pub(crate) fn via_bot_user_id(&self) -> i64 {
        self.imp().via_bot_user_id.get()
    }

    fn set_reply_markup(&self, reply_markup: Option<tdlib::enums::ReplyMarkup>) {
        let imp = self.imp();
        if *imp.reply_markup.borrow() == reply_markup {
            return;
        }
        imp.reply_markup.replace(reply_markup);
        self.emit_by_name::<()>("reply-markup-changed", &[]);
    }

    /// Emitted whenever the reply markup of the message changes.
    pub(crate) fn connect_reply_markup_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("reply-markup-changed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn media_album_id(&self) -> i64 {
        self.imp().media_album_id.get()
    }

    /// Returns `true` if this message is a photo or video belonging to a media album.
    pub(crate) fn is_album_media(&self) -> bool {
        self.media_album_id() != 0
            && matches!(
                self.imp().content.borrow().0,
                tdlib::enums::MessageContent::MessagePhoto(_)
                    | tdlib::enums::MessageContent::MessageVideo(_)
            )
    }

    pub(crate) fn forum_topic_id(&self) -> Option<i32> {
        self.imp().forum_topic_id.get()
    }

    pub(crate) fn chat_(&self) -> model::Chat {
        self.chat().unwrap()
    }

    pub(crate) fn properties_fetched(&self) -> bool {
        self.imp().properties_fetched.get()
    }

    pub(crate) fn can_be_edited_cached(&self) -> bool {
        self.imp().can_be_edited.get()
    }

    pub(crate) fn can_be_deleted_only_for_self_cached(&self) -> bool {
        self.imp().can_be_deleted_only_for_self.get()
    }

    pub(crate) fn can_be_deleted_for_all_users_cached(&self) -> bool {
        self.imp().can_be_deleted_for_all_users.get()
    }

    pub(crate) fn can_be_forwarded_cached(&self) -> bool {
        if self.imp().properties_fetched.get() {
            self.imp().can_be_forwarded.get()
        } else {
            true
        }
    }

    pub(crate) fn can_be_pinned_cached(&self) -> bool {
        self.imp().can_be_pinned.get()
    }

    pub(crate) fn can_get_link_cached(&self) -> bool {
        if self.imp().properties_fetched.get() {
            self.imp().can_get_link.get()
        } else {
            matches!(
                self.chat_().chat_type(),
                model::ChatType::Supergroup(_)
            )
        }
    }

    /// Plain text (or media caption) suitable for copying to the clipboard.
    pub(crate) fn plain_text(&self) -> Option<String> {
        let text = match &self.imp().content.borrow().0 {
            tdlib::enums::MessageContent::MessageText(c) => c.text.text.clone(),
            tdlib::enums::MessageContent::MessagePhoto(c) => c.caption.text.clone(),
            tdlib::enums::MessageContent::MessageVideo(c) => c.caption.text.clone(),
            tdlib::enums::MessageContent::MessageAnimation(c) => c.caption.text.clone(),
            tdlib::enums::MessageContent::MessageDocument(c) => c.caption.text.clone(),
            tdlib::enums::MessageContent::MessageAudio(c) => c.caption.text.clone(),
            tdlib::enums::MessageContent::MessageVoiceNote(c) => c.caption.text.clone(),
            tdlib::enums::MessageContent::MessagePoll(c) => c.poll.question.text.clone(),
            tdlib::enums::MessageContent::MessageChecklist(c) => c.list.title.text.clone(),
            tdlib::enums::MessageContent::MessageContact(c) => {
                format!(
                    "{} {} ({})",
                    c.contact.first_name, c.contact.last_name, c.contact.phone_number
                )
                .trim()
                .to_string()
            }
            _ => String::new(),
        };
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    /// Lazily fetches TDLib message properties (edit/delete permissions) on demand
    /// (e.g. when opening the context menu), caching the result on this message.
    pub(crate) async fn fetch_properties(&self) {
        let imp = self.imp();
        if imp.properties_fetched.get() || imp.properties_fetching.replace(true) {
            return;
        }

        let Some(chat) = self.chat() else {
            imp.properties_fetching.set(false);
            return;
        };
        let message_id = self.id();
        if message_id == 0 {
            imp.properties_fetched.set(true);
            imp.properties_fetching.set(false);
            return;
        }

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();

        match tdlib::functions::get_message_properties(chat_id, message_id, client_id).await {
            Ok(tdlib::enums::MessageProperties::MessageProperties(props)) => {
                self.set_can_be_edited(props.can_be_edited);
                self.set_can_be_deleted_only_for_self(props.can_be_deleted_only_for_self);
                self.set_can_be_deleted_for_all_users(props.can_be_deleted_for_all_users);
                imp.can_be_forwarded.set(props.can_be_forwarded);
                imp.can_be_pinned.set(props.can_be_pinned);
                imp.can_get_link.set(props.can_get_link);
                imp.properties_fetched.set(true);
            }
            Err(e) => {
                log::warn!("Failed to fetch message properties (msg={message_id}): {e:?}");
            }
        }
        imp.properties_fetching.set(false);
    }

    /// Lazily parses and caches Pango markup for message text or media caption.
    /// Automatically invalidated when `Update::MessageContent` updates the message.
    pub(crate) fn formatted_markup(&self) -> String {
        let imp = self.imp();
        if let Some(cached) = imp.cached_markup.borrow().as_ref() {
            return cached.clone();
        }

        let markup = match &imp.content.borrow().0 {
            tdlib::enums::MessageContent::MessageText(content) => {
                utils::parse_formatted_text(content.text.clone())
            }
            tdlib::enums::MessageContent::MessagePhoto(content) => {
                utils::parse_formatted_text(content.caption.clone())
            }
            tdlib::enums::MessageContent::MessageVideo(content) => {
                utils::parse_formatted_text(content.caption.clone())
            }
            tdlib::enums::MessageContent::MessageAnimation(content) => {
                utils::parse_formatted_text(content.caption.clone())
            }
            tdlib::enums::MessageContent::MessageDocument(content) => {
                utils::parse_formatted_text(content.caption.clone())
            }
            tdlib::enums::MessageContent::MessageAudio(content) => {
                utils::parse_formatted_text(content.caption.clone())
            }
            tdlib::enums::MessageContent::MessageVoiceNote(content) => {
                utils::parse_formatted_text(content.caption.clone())
            }
            _ => format!("<i>{}</i>", gettext("This message is unsupported")),
        };

        imp.cached_markup.replace(Some(markup.clone()));
        markup
    }

    /// Lazily parses and caches Pango markups for a poll (`question`, `explanation`, `options`).
    /// Invalidated when `set_content` updates the message.
    pub(crate) fn poll_markups(&self) -> Option<(String, String, Vec<String>)> {
        let imp = self.imp();
        if let Some(imp::CachedExtraMarkup::Poll {
            question,
            explanation,
            options,
        }) = imp.cached_extra_markup.borrow().as_ref()
        {
            return Some((question.clone(), explanation.clone(), options.clone()));
        }

        let tdlib::enums::MessageContent::MessagePoll(data) = &imp.content.borrow().0 else {
            return None;
        };
        let poll = &data.poll;
        let question = utils::parse_formatted_text(poll.question.clone());
        let explanation = match &poll.r#type {
            tdlib::enums::PollType::Quiz(quiz) => {
                utils::parse_formatted_text(quiz.explanation.clone())
            }
            tdlib::enums::PollType::Regular(_) => String::new(),
        };
        let options: Vec<String> = poll
            .options
            .iter()
            .map(|opt| utils::parse_formatted_text(opt.text.clone()))
            .collect();

        imp.cached_extra_markup
            .replace(Some(imp::CachedExtraMarkup::Poll {
                question: question.clone(),
                explanation: explanation.clone(),
                options: options.clone(),
            }));
        Some((question, explanation, options))
    }

    /// Lazily parses and caches Pango markups for a checklist (`title`, `tasks`).
    /// Invalidated when `set_content` updates the message.
    pub(crate) fn checklist_markups(&self) -> Option<(String, Vec<String>)> {
        let imp = self.imp();
        if let Some(imp::CachedExtraMarkup::Checklist { title, tasks }) =
            imp.cached_extra_markup.borrow().as_ref()
        {
            return Some((title.clone(), tasks.clone()));
        }

        let tdlib::enums::MessageContent::MessageChecklist(data) = &imp.content.borrow().0 else {
            return None;
        };
        let title = utils::parse_formatted_text(data.list.title.clone());
        let tasks: Vec<String> = data
            .list
            .tasks
            .iter()
            .map(|task| utils::parse_formatted_text(task.text.clone()))
            .collect();

        imp.cached_extra_markup
            .replace(Some(imp::CachedExtraMarkup::Checklist {
                title: title.clone(),
                tasks: tasks.clone(),
            }));
        Some((title, tasks))
    }

    /// Lazily formats and caches the localized message time string.
    pub(crate) fn formatted_time(&self) -> &str {
        let mode = utils::time_format_mode();
        let idx = (mode as usize).min(2);
        self.imp().cached_times[idx].get_or_init(|| {
            glib::DateTime::from_unix_utc(self.date() as i64)
                .and_then(|t| t.to_local())
                .and_then(|t| {
                    let fmt = match mode {
                        utils::TIME_FORMAT_24H => "%H:%M".to_string(),
                        utils::TIME_FORMAT_12H => "%l:%M %p".to_string(),
                        // Translators: This is a time representation, without seconds.
                        // Here you may want to change to a 24-hours representation, based on your locale.
                        // You can use this site to learn more: https://www.strfti.me/
                        _ => gettext("%l:%M %p"),
                    };
                    t.format(&fmt)
                })
                .map(|s| s.to_string())
                .unwrap_or_default()
        })
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        match update {
            MessageContent(data) => {
                let new_content = model::BoxedMessageContent(data.new_content);
                self.set_content(new_content);
            }
            MessageEdited(data) => {
                self.set_is_edited(data.edit_date > 0);
                self.set_reply_markup(data.reply_markup);
            }
            MessageInteractionInfo(data) => self.interaction_info().update(data.interaction_info),
            _ => {}
        }
    }

    pub(crate) async fn delete(&self, revoke: bool) -> Result<(), tdlib::types::Error> {
        let chat = self.chat_();
        chat.delete_messages(vec![self.id()], revoke).await
    }

    pub(crate) fn is_deleted(&self) -> bool {
        self.deleted_at() != 0
    }

    pub(crate) fn set_deleted_at(&self, deleted_at: i64) {
        if self.deleted_at() == deleted_at {
            return;
        }
        self.imp().deleted_at.set(deleted_at);
        self.notify_deleted_at();
    }

    pub(crate) fn is_archived(&self) -> bool {
        self.imp().is_archived.get()
    }

    pub(crate) fn set_archived(&self, archived: bool) {
        self.imp().is_archived.set(archived);
    }

    pub(crate) fn with_content<R>(
        &self,
        f: impl FnOnce(&tdlib::enums::MessageContent) -> R,
    ) -> R {
        f(&self.imp().content.borrow().0)
    }

    fn set_content(&self, content: model::BoxedMessageContent) {
        if *self.imp().content.borrow() == content {
            return;
        }
        let imp = self.imp();
        imp.content.replace(content);
        imp.cached_markup.replace(None);
        imp.cached_extra_markup.replace(None);
        self.notify_content();
    }

    fn set_is_edited(&self, is_edited: bool) {
        if self.is_edited() == is_edited {
            return;
        }
        self.imp().is_edited.set(is_edited);
        self.notify_is_edited();
    }

    fn set_can_be_edited(&self, can_be_edited: bool) {
        if self.imp().can_be_edited.get() == can_be_edited {
            return;
        }
        self.imp().can_be_edited.set(can_be_edited);
        self.notify_can_be_edited();
    }

    fn set_can_be_deleted_only_for_self(&self, can_be_deleted_only_for_self: bool) {
        if self.imp().can_be_deleted_only_for_self.get() == can_be_deleted_only_for_self {
            return;
        }
        self.imp()
            .can_be_deleted_only_for_self
            .set(can_be_deleted_only_for_self);
        self.notify_can_be_deleted_only_for_self();
    }

    fn set_can_be_deleted_for_all_users(&self, can_be_deleted_for_all_users: bool) {
        if self.imp().can_be_deleted_for_all_users.get() == can_be_deleted_for_all_users {
            return;
        }
        self.imp()
            .can_be_deleted_for_all_users
            .set(can_be_deleted_for_all_users);
        self.notify_can_be_deleted_for_all_users();
    }

    pub(crate) fn sender_name_expression(&self) -> gtk::Expression {
        match self.sender() {
            MessageSender::User(user) => {
                let user_expression = gtk::ConstantExpression::new(user);
                expressions::user_display_name(&user_expression)
            }
            MessageSender::Chat(chat) => gtk::ConstantExpression::new(chat)
                .chain_property::<model::Chat>("title")
                .upcast(),
        }
    }

    pub(crate) fn sender_display_name_expression(&self) -> gtk::Expression {
        if self.chat_().is_own_chat() {
            self.forward_info()
                .map(|forward_info| forward_info.origin())
                .map(|forward_origin| match forward_origin {
                    model::MessageForwardOrigin::User(user) => {
                        let user_expression = gtk::ObjectExpression::new(&user);
                        expressions::user_display_name(&user_expression)
                    }
                    model::MessageForwardOrigin::Chat { chat, .. }
                    | model::MessageForwardOrigin::Channel { chat, .. } => {
                        gtk::ConstantExpression::new(chat)
                            .chain_property::<model::Chat>("title")
                            .upcast()
                    }
                    model::MessageForwardOrigin::HiddenUser { sender_name }
                    | model::MessageForwardOrigin::MessageImport { sender_name } => {
                        gtk::ConstantExpression::new(sender_name).upcast()
                    }
                })
                .unwrap_or_else(|| self.sender_name_expression())
        } else {
            self.sender_name_expression()
        }
    }
}
