pub(crate) mod album;
pub(crate) mod audio;
mod base;
mod bubble;
mod cell_scope;
mod document;
mod edit_history;
mod indicators;
pub(crate) mod inline_keyboard;
pub(crate) mod interactive;
mod label;
mod location;
mod media_picture;
mod photo;
pub(crate) mod poll;
pub(crate) mod reactions;
mod reply;
mod sticker;
mod text;
mod venue;
mod video;
pub(crate) mod video_note;
pub(crate) mod voice_note;

use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::album::MessageAlbum;
pub(crate) use self::audio::MessageAudio;
pub(crate) use self::base::MessageBase;
pub(crate) use self::base::MessageBaseExt;
pub(crate) use self::base::MessageBaseImpl;
pub(crate) use self::bubble::MessageBubble;
pub(crate) use self::document::MessageDocument;
pub(crate) use self::document::StatusIndicator as MessageDocumentStatusIndicator;
pub(crate) use self::indicators::MessageIndicators;
pub(crate) use self::interactive::MessageChecklist;
pub(crate) use self::interactive::MessageContact;
pub(crate) use self::interactive::MessageDice;
pub(crate) use self::label::MessageLabel;
pub(crate) use self::location::MessageLocation;
pub(crate) use self::media_picture::MediaPicture;
pub(crate) use self::photo::MessagePhoto;
pub(crate) use self::poll::MessagePoll;
pub(crate) use self::reactions::MessageReactionsBar;
pub(crate) use self::reply::MessageReply;
pub(crate) use self::sticker::MessageSticker;
pub(crate) use self::text::MessageText;
pub(crate) use self::venue::MessageVenue;
pub(crate) use self::video::MessageVideo;
pub(crate) use self::video_note::MessageVideoNote;
pub(crate) use self::voice_note::MessageVoiceNote;
use crate::model;
use crate::ui;
use crate::utils;

const AVATAR_SIZE: i32 = 32;
const SPACING: i32 = 6;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/mod.ui")]
    pub(crate) struct Row {
        /// A `model::Message` or `SponsoredMessage`
        pub(super) message: RefCell<Option<glib::Object>>,
        /// Currently visible content widget
        pub(super) content: RefCell<Option<gtk::Widget>>,
        /// Pool of per-type content widgets kept alive across ListView recycling
        pub(super) content_pool: RefCell<HashMap<TypeId, gtk::Widget>>,
        /// Reusable avatar widget (toggled via visibility instead of destroyed/recreated)
        pub(super) avatar: RefCell<Option<ui::Avatar>>,
        /// Scope guarding per-bind async work on this recycled row
        pub(super) scope: super::cell_scope::CellScope,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "PaplMessageRow";
        type Type = super::Row;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_instance_callbacks();

            klass.install_action("message-row.reply", None, move |widget, _, _| {
                widget.reply()
            });
            klass.install_action("message-row.react", None, move |widget, _, _| {
                widget.open_reaction_picker()
            });
            klass.install_action("message-row.forward", None, move |widget, _, _| {
                widget.forward()
            });
            klass.install_action("message-row.select", None, move |widget, _, _| {
                widget.select_message()
            });
            klass.install_action("message-row.copy-text", None, move |widget, _, _| {
                widget.copy_text()
            });
            klass.install_action("message-row.copy-link", None, move |widget, _, _| {
                widget.copy_link()
            });
            klass.install_action("message-row.pin", None, move |widget, _, _| {
                widget.pin_message()
            });
            klass.install_action("message-row.edit", None, move |widget, _, _| widget.edit());
            klass.install_action("message-row.edit-history", None, move |widget, _, _| {
                widget.show_edit_history()
            });
            klass.install_action("message-row.forget-deleted", None, move |widget, _, _| {
                widget.forget_deleted()
            });
            klass.install_action("message-row.revoke-delete", None, move |widget, _, _| {
                widget.show_delete_dialog(true)
            });
            klass.install_action("message-row.delete", None, move |widget, _, _| {
                widget.show_delete_dialog(false)
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Row {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<glib::Object>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.message().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.obj().unbind();
            if let Some(avatar) = self.avatar.take() {
                avatar.unparent();
            }

            self.content.replace(None);
            for (_, widget) in self.content_pool.borrow_mut().drain() {
                widget.unparent();
            }
        }
    }

    impl WidgetImpl for Row {}
}

glib::wrapper! {
    pub(crate) struct Row(ObjectSubclass<imp::Row>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

#[gtk::template_callbacks]
impl Row {
    pub(crate) fn new(message: &glib::Object) -> Self {
        let layout_manager = gtk::BoxLayout::builder().spacing(SPACING).build();
        glib::Object::builder()
            .property("layout-manager", layout_manager)
            .property("message", message)
            .build()
    }

    pub(crate) fn pause_media(&self) {
        let content = self.imp().content.borrow().clone();
        if let Some(content) = content {
            pause_content_widget(&content);
        }
    }

    /// Called when the enclosing `ChatHistoryRow` is unbound from a `GtkListItem`.
    pub(crate) fn unbind(&self) {
        self.pause_media();
        let imp = self.imp();
        imp.scope.unbind();
        if let Some(content) = imp.content.borrow().as_ref() {
            unbind_content_widget(content);
        }
        if let Some(album) = imp
            .content_pool
            .borrow()
            .get(&TypeId::of::<ui::MessageAlbum>())
        {
            unbind_content_widget(album);
        }
        if let Some(avatar) = imp.avatar.borrow().as_ref() {
            avatar.set_item(None);
        }
        imp.message.replace(None);
    }

    /// Lazily fetches TDLib message properties only when the user actually opens
    /// the context menu, instead of spamming RPCs during ListView scrolling.
    pub(crate) fn prepare_context_menu(&self) {
        self.update_actions_from_cached();

        let Some(message) = self.primary_message() else {
            return;
        };

        if message.properties_fetched() {
            return;
        }

        let target_id = message.id();
        let gen = self.imp().scope.generation();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            message,
            async move {
                message.fetch_properties().await;
                if obj.imp().scope.is_current(gen)
                    && obj.primary_message().map(|m| m.id()) == Some(target_id)
                {
                    obj.update_actions_from_cached();
                }
            }
        ));
    }

    #[template_callback]
    fn on_released(&self, n_press: i32, _x: f64, _y: f64) {
        if n_press == 2 && self.can_reply_to_message() {
            self.reply();
        }
    }

    fn reply(&self) {
        if let Some(message) = self.primary_message() {
            let _ = self.activate_action("chat-history.reply", Some(&message.id().to_variant()));
        }
    }

    fn edit(&self) {
        if let Some(message) = self.primary_message() {
            let _ = self.activate_action("chat-history.edit", Some(&message.id().to_variant()));
        }
    }

    fn show_edit_history(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let Some(session) = chat.session() else {
            return;
        };
        let archive = session.message_archive();
        let chat_id = chat.id();
        let message_id = message.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let versions = archive.versions(chat_id, message_id).await;
                edit_history::dialog(&versions).present(Some(&obj));
            }
        ));
    }

    fn forget_deleted(&self) {
        if let Some(message) = self.primary_message() {
            if message.is_deleted() {
                message.chat_().forget_deleted_messages(vec![message.id()]);
            }
        }
    }

    fn open_reaction_picker(&self) {
        let content = self.imp().content.borrow().clone();
        if let Some(widget) = content {
            if let Some(bubble) = find_message_bubble(&widget) {
                bubble.open_reaction_picker();
            } else if let Some(sticker) = widget.downcast_ref::<ui::MessageSticker>() {
                sticker.open_reaction_picker();
            } else if let Some(video_note) = widget.downcast_ref::<ui::MessageVideoNote>() {
                video_note.open_reaction_picker();
            }
        }
    }

    fn forward(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let ids: Vec<i64> = {
            let current = self.imp().message.borrow();
            if let Some(album) = current
                .as_ref()
                .and_then(|o| o.downcast_ref::<model::ChatHistoryItem>())
                .and_then(|item| item.album_messages())
            {
                album.iter().map(|m| m.id()).collect()
            } else {
                vec![message.id()]
            }
        };
        let dialog = ui::ForwardDialog::new_multiple(&chat, ids);
        dialog.present(Some(self));
    }

    fn select_message(&self) {
        if let Some(message) = self.primary_message() {
            let _ = self.activate_action(
                "chat-history.select-message",
                Some(&message.id().to_variant()),
            );
        }
    }

    fn copy_text(&self) {
        if let Some(text) = self.copyable_plain_text() {
            self.clipboard().set_text(&text);
            utils::show_toast(self, gettext("Message copied to clipboard"));
        }
    }

    fn copy_link(&self) {
        if let Some(message) = self.primary_message() {
            let chat = message.chat_();
            let message_id = message.id();
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    ui::copy_message_link(&chat, message_id, &obj).await;
                }
            ));
        }
    }

    fn pin_message(&self) {
        if let Some(message) = self.primary_message() {
            let chat = message.chat_();
            let message_id = message.id();
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    match chat.pin_message(message_id, false, false).await {
                        Ok(()) => {
                            utils::show_toast(&obj, gettext("Message pinned"));
                            let _ = obj.activate_action("chat-history.refresh-pinned", None);
                        }
                        Err(e) => {
                            log::warn!("Failed to pin message {message_id}: {e:?}");
                            utils::show_toast(&obj, gettext("Failed to pin message"));
                        }
                    }
                }
            ));
        }
    }

    fn show_delete_dialog(&self, revoke: bool) {
        let Some(window) = self.root().and_then(|root| root.downcast::<gtk::Window>().ok()) else {
            return;
        };

        let message = if revoke {
            gettext("Do you want to delete this message for <b>everyone</b>?")
        } else {
            gettext("Do you want to delete this message?")
        };

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Confirm Message Deletion"))
            .body_use_markup(true)
            .body(message)
            .default_response("no")
            .close_response("no")
            .build();

        dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
        dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

        dialog.choose(
            Some(&window),
            gio::Cancellable::NONE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |response| {
                    if response == "yes" {
                        let current = obj.message();
                        if let Some(item) = current.downcast_ref::<model::ChatHistoryItem>() {
                            if let Some(messages) = item.album_messages() {
                                if let Some(first) = messages.first() {
                                    let chat = first.chat_();
                                    let ids: Vec<i64> = messages.iter().map(|m| m.id()).collect();
                                    utils::spawn(async move {
                                        if let Err(e) = chat.delete_messages(ids, revoke).await {
                                            log::warn!(
                                                "Error deleting album messages (revoke = {}): {:?}",
                                                revoke,
                                                e
                                            );
                                        }
                                    });
                                }
                            }
                        } else if let Ok(message) = current.downcast::<model::Message>() {
                            utils::spawn(async move {
                                if let Err(e) = message.delete(revoke).await {
                                    log::warn!(
                                        "Error deleting a message (revoke = {}): {:?}",
                                        revoke,
                                        e
                                    );
                                }
                            });
                        }
                    }
                }
            ),
        );
    }

    fn primary_message(&self) -> Option<model::Message> {
        let current = self.imp().message.borrow();
        let obj = current.as_ref()?;
        primary_message_from_object(obj)
    }

    fn copyable_plain_text(&self) -> Option<String> {
        let current = self.imp().message.borrow();
        let obj = current.as_ref()?;
        if let Some(message) = obj.downcast_ref::<model::Message>() {
            return message.plain_text();
        }
        if let Some(item) = obj.downcast_ref::<model::ChatHistoryItem>() {
            if let Some(messages) = item.album_messages() {
                let parts: Vec<String> = messages.iter().filter_map(|m| m.plain_text()).collect();
                if !parts.is_empty() {
                    return Some(parts.join("\n"));
                }
            }
        }
        None
    }

    pub(crate) fn message(&self) -> glib::Object {
        self.imp().message.borrow().clone().unwrap()
    }

    pub(crate) fn set_message(&self, message: glib::Object) {
        let imp = self.imp();

        if imp.message.borrow().as_ref() == Some(&message) {
            return;
        }

        imp.scope.bump_generation();

        if let Some(primary) = primary_message_from_object(&message) {
            let show_avatar = if primary.is_outgoing() {
                false
            } else if primary.chat_().is_own_chat() {
                primary.forward_info().is_some()
            } else {
                match primary.chat_().chat_type() {
                    model::ChatType::BasicGroup(_) => true,
                    model::ChatType::Supergroup(supergroup) => !supergroup.is_channel(),
                    _ => false,
                }
            };

            if show_avatar {
                let avatar = {
                    let mut avatar_borrow = imp.avatar.borrow_mut();
                    if let Some(avatar) = avatar_borrow.clone() {
                        avatar
                    } else {
                        let avatar = ui::Avatar::new();
                        avatar.set_size(AVATAR_SIZE);
                        avatar.set_valign(gtk::Align::End);

                        // Insert at the beginning
                        avatar.insert_after(self, gtk::Widget::NONE);

                        *avatar_borrow = Some(avatar.clone());
                        avatar
                    }
                };

                avatar.set_visible(true);

                if primary.chat_().is_own_chat() {
                    if let Some(forward_info) = primary.forward_info() {
                        match forward_info.origin() {
                            model::MessageForwardOrigin::User(user) => {
                                avatar.set_custom_text(None);
                                avatar.set_item(Some(user.upcast()));
                            }
                            model::MessageForwardOrigin::Chat { chat, .. }
                            | model::MessageForwardOrigin::Channel { chat, .. } => {
                                avatar.set_custom_text(None);
                                avatar.set_item(Some(chat.upcast()));
                            }
                            model::MessageForwardOrigin::HiddenUser { sender_name }
                            | model::MessageForwardOrigin::MessageImport { sender_name } => {
                                avatar.set_item(None);
                                avatar.set_custom_text(Some(&sender_name));
                            }
                        }
                    }
                } else {
                    let avatar_item = match primary.sender() {
                        model::MessageSender::User(user) => user.upcast(),
                        model::MessageSender::Chat(chat) => chat.upcast(),
                    };
                    avatar.set_custom_text(None);
                    avatar.set_item(Some(avatar_item));
                }
            } else if let Some(avatar) = imp.avatar.borrow().as_ref() {
                avatar.set_visible(false);
            }
        } else if let Some(avatar) = imp.avatar.borrow().as_ref() {
            avatar.set_visible(false);
        }

        self.update_content(message.clone());

        imp.message.replace(Some(message));

        // Only update visual deleted state on hot scroll bind; context-menu actions
        // are computed on demand in `prepare_context_menu()`.
        let is_deleted = self
            .primary_message()
            .is_some_and(|m| m.is_deleted());
        if is_deleted {
            if !self.has_css_class("deleted-message") {
                self.add_css_class("deleted-message");
            }
        } else if self.has_css_class("deleted-message") {
            self.remove_css_class("deleted-message");
        }

        self.notify("message");
    }

    fn can_reply_to_message(&self) -> bool {
        if let Some(message) = self.primary_message() {
            can_send_messages_in_chat(&message.chat_())
        } else {
            false
        }
    }

    fn can_edit_message_cached(&self) -> bool {
        if let Some(message) = self
            .imp()
            .message
            .borrow()
            .as_ref()
            .and_then(|m| m.downcast_ref::<model::Message>())
        {
            let is_text_message = message.with_content(|c| {
                matches!(c, tdlib::enums::MessageContent::MessageText(_))
            });

            is_text_message
                && message.can_be_edited_cached()
                && can_send_messages_in_chat(&message.chat_())
        } else {
            false
        }
    }

    fn update_actions_from_cached(&self) {
        self.action_set_enabled("message-row.reply", self.can_reply_to_message());
        self.action_set_enabled("message-row.edit", self.can_edit_message_cached());

        if let Some(message) = self.primary_message() {
            let can_react_widget = self.imp().content.borrow().as_ref().is_some_and(|c| {
                find_message_bubble(c).is_some()
                    || c.is::<ui::MessageSticker>()
                    || c.is::<ui::MessageVideoNote>()
            });
            let is_deleted = message.is_deleted();
            if is_deleted {
                if !self.has_css_class("deleted-message") {
                    self.add_css_class("deleted-message");
                }
            } else if self.has_css_class("deleted-message") {
                self.remove_css_class("deleted-message");
            }
            self.action_set_enabled("message-row.react", can_react_widget && !is_deleted);
            self.action_set_enabled(
                "message-row.forward",
                !is_deleted && message.can_be_forwarded_cached(),
            );
            self.action_set_enabled("message-row.select", true);
            self.action_set_enabled("message-row.copy-text", self.copyable_plain_text().is_some());
            self.action_set_enabled(
                "message-row.copy-link",
                !is_deleted && message.can_get_link_cached(),
            );
            self.action_set_enabled(
                "message-row.pin",
                !is_deleted && message.can_be_pinned_cached(),
            );
            self.action_set_enabled("message-row.edit-history", message.is_edited());
            self.action_set_enabled("message-row.forget-deleted", is_deleted);
            self.action_set_enabled(
                "message-row.delete",
                !is_deleted && message.can_be_deleted_only_for_self_cached(),
            );
            self.action_set_enabled(
                "message-row.revoke-delete",
                !is_deleted && message.can_be_deleted_for_all_users_cached(),
            );
        } else {
            self.remove_css_class("deleted-message");
            self.action_set_enabled("message-row.react", false);
            self.action_set_enabled("message-row.forward", false);
            self.action_set_enabled("message-row.select", false);
            self.action_set_enabled("message-row.copy-text", false);
            self.action_set_enabled("message-row.copy-link", false);
            self.action_set_enabled("message-row.pin", false);
            self.action_set_enabled("message-row.edit-history", false);
            self.action_set_enabled("message-row.forget-deleted", false);
            self.action_set_enabled("message-row.delete", false);
            self.action_set_enabled("message-row.revoke-delete", false);
        }
    }

    fn update_content(&self, message: glib::Object) {
        use tdlib::enums::MessageContent::*;

        let is_outgoing = if let Some(message_) = message.downcast_ref::<model::Message>() {
            // Do not mark channel messages as outgoing
            let is_outgoing = match message_.chat_().chat_type() {
                model::ChatType::Supergroup(data) if data.is_channel() => false,
                _ => message_.is_outgoing(),
            };

            enum ContentKind {
                Video,
                VoiceNote,
                VideoNote,
                Audio,
                Poll,
                Checklist,
                Contact,
                Dice,
                Sticker,
                Location,
                Photo,
                Document,
                Venue,
                Text,
            }
            let kind = message_.with_content(|content| match content {
                MessageAnimation(_) | MessageVideo(_) => ContentKind::Video,
                MessageVoiceNote(_) => ContentKind::VoiceNote,
                MessageVideoNote(_) => ContentKind::VideoNote,
                MessageAudio(_) => ContentKind::Audio,
                MessagePoll(_) => ContentKind::Poll,
                MessageChecklist(_) => ContentKind::Checklist,
                MessageContact(_) => ContentKind::Contact,
                MessageDice(_) => ContentKind::Dice,
                MessageAnimatedEmoji(data)
                    if data
                        .animated_emoji
                        .sticker
                        .as_ref()
                        .is_some_and(|s| {
                            matches!(
                                s.format,
                                tdlib::enums::StickerFormat::Webp
                                    | tdlib::enums::StickerFormat::Tgs
                                    | tdlib::enums::StickerFormat::Webm
                            )
                        }) =>
                {
                    ContentKind::Sticker
                }
                MessageLocation(_) => ContentKind::Location,
                MessagePhoto(_) => ContentKind::Photo,
                MessageSticker(data)
                    if matches!(
                        data.sticker.format,
                        tdlib::enums::StickerFormat::Webp
                            | tdlib::enums::StickerFormat::Tgs
                            | tdlib::enums::StickerFormat::Webm
                    ) =>
                {
                    ContentKind::Sticker
                }
                MessageDocument(_) => ContentKind::Document,
                MessageVenue(_) => ContentKind::Venue,
                _ => ContentKind::Text,
            });
            match kind {
                ContentKind::Video => {
                    self.update_specific_content::<_, ui::MessageVideo>(message_);
                }
                ContentKind::VoiceNote => {
                    self.update_specific_content::<_, ui::MessageVoiceNote>(message_);
                }
                ContentKind::VideoNote => {
                    self.update_specific_content::<_, ui::MessageVideoNote>(message_);
                }
                ContentKind::Audio => {
                    self.update_specific_content::<_, ui::MessageAudio>(message_);
                }
                ContentKind::Poll => {
                    self.update_specific_content::<_, ui::MessagePoll>(message_);
                }
                ContentKind::Checklist => {
                    self.update_specific_content::<_, ui::MessageChecklist>(message_);
                }
                ContentKind::Contact => {
                    self.update_specific_content::<_, ui::MessageContact>(message_);
                }
                ContentKind::Dice => {
                    self.update_specific_content::<_, ui::MessageDice>(message_);
                }
                ContentKind::Sticker => {
                    self.update_specific_content::<_, ui::MessageSticker>(message_);
                }
                ContentKind::Location => {
                    self.update_specific_content::<_, ui::MessageLocation>(message_);
                }
                ContentKind::Photo => {
                    self.update_specific_content::<_, ui::MessagePhoto>(message_);
                }
                ContentKind::Document => {
                    self.update_specific_content::<_, ui::MessageDocument>(message_);
                }
                ContentKind::Venue => {
                    self.update_specific_content::<_, ui::MessageVenue>(message_);
                }
                ContentKind::Text => {
                    self.update_specific_content::<_, ui::MessageText>(&message);
                }
            }

            is_outgoing
        } else if let Some(item) = message.downcast_ref::<model::ChatHistoryItem>() {
            let is_outgoing = item
                .message()
                .map(|m| match m.chat_().chat_type() {
                    model::ChatType::Supergroup(data) if data.is_channel() => false,
                    _ => m.is_outgoing(),
                })
                .unwrap_or(false);
            self.update_specific_content::<_, ui::MessageAlbum>(item);
            is_outgoing
        } else {
            self.update_specific_content::<_, ui::MessageText>(&message);
            false
        };

        if let Some(content) = self.imp().content.borrow().as_ref() {
            if is_outgoing {
                content.set_halign(gtk::Align::End);
            } else {
                content.set_halign(gtk::Align::Start);
            }
        }
    }

    fn update_specific_content<M, B>(&self, message: &M)
    where
        B: MessageBaseExt<Message = M> + 'static,
    {
        let imp = self.imp();
        let mut content_ref = imp.content.borrow_mut();

        if let Some(existing) = content_ref.as_ref().and_then(|c| c.downcast_ref::<B>()) {
            existing.set_message(message);
            existing.set_visible(true);
            return;
        }

        if let Some(old_content) = content_ref.as_ref() {
            unbind_content_widget(old_content);
            old_content.set_visible(false);
        }

        let type_id = TypeId::of::<B>();
        let widget = {
            let mut pool = imp.content_pool.borrow_mut();
            if let Some(pooled) = pool.get(&type_id) {
                if let Some(typed) = pooled.downcast_ref::<B>() {
                    typed.set_message(message);
                }
                pooled.set_visible(true);
                pooled.clone()
            } else {
                // Parent BEFORE `set_message` so HiDPI `scale_factor()` is already known,
                // preventing double-decoding and sticker cache-key mismatches on first bind.
                let content = B::new_empty();
                content.set_hexpand(true);
                content.set_valign(gtk::Align::Start);
                content.insert_before(self, gtk::Widget::NONE);
                content.set_message(message);
                let upcasted: gtk::Widget = content.upcast();
                pool.insert(type_id, upcasted.clone());
                upcasted
            }
        };

        *content_ref = Some(widget);
    }
}

fn primary_message_from_object(obj: &glib::Object) -> Option<model::Message> {
    if let Some(message) = obj.downcast_ref::<model::Message>() {
        Some(message.clone())
    } else if let Some(item) = obj.downcast_ref::<model::ChatHistoryItem>() {
        item.message().cloned()
    } else {
        None
    }
}

fn unbind_content_widget(widget: &gtk::Widget) {
    if let Some(video) = widget.downcast_ref::<ui::MessageVideo>() {
        video.unbind();
    } else if let Some(text) = widget.downcast_ref::<ui::MessageText>() {
        text.unbind();
    } else if let Some(photo) = widget.downcast_ref::<ui::MessagePhoto>() {
        photo.unbind();
    } else if let Some(voice) = widget.downcast_ref::<ui::MessageVoiceNote>() {
        voice.unbind();
    } else if let Some(vnote) = widget.downcast_ref::<ui::MessageVideoNote>() {
        vnote.unbind();
    } else if let Some(audio) = widget.downcast_ref::<ui::MessageAudio>() {
        audio.unbind();
    } else if let Some(poll) = widget.downcast_ref::<ui::MessagePoll>() {
        poll.unbind();
    } else if let Some(checklist) = widget.downcast_ref::<ui::MessageChecklist>() {
        checklist.unbind();
    } else if let Some(contact) = widget.downcast_ref::<ui::MessageContact>() {
        contact.unbind();
    } else if let Some(dice) = widget.downcast_ref::<ui::MessageDice>() {
        dice.unbind();
    } else if let Some(document) = widget.downcast_ref::<ui::MessageDocument>() {
        document.unbind();
    } else if let Some(location) = widget.downcast_ref::<ui::MessageLocation>() {
        location.unbind();
    } else if let Some(venue) = widget.downcast_ref::<ui::MessageVenue>() {
        venue.unbind();
    } else if let Some(sticker) = widget.downcast_ref::<ui::MessageSticker>() {
        sticker.unbind();
    } else if let Some(album) = widget.downcast_ref::<ui::MessageAlbum>() {
        album.unbind();
    }
}

fn pause_content_widget(widget: &gtk::Widget) {
    if let Some(video) = widget.downcast_ref::<ui::MessageVideo>() {
        video.pause_media();
    } else if let Some(voice) = widget.downcast_ref::<ui::MessageVoiceNote>() {
        voice.pause_media();
    } else if let Some(vnote) = widget.downcast_ref::<ui::MessageVideoNote>() {
        vnote.pause_media();
    } else if let Some(audio) = widget.downcast_ref::<ui::MessageAudio>() {
        audio.pause_media();
    } else if let Some(sticker) = widget.downcast_ref::<ui::MessageSticker>() {
        sticker.pause_media();
    } else if let Some(album) = widget.downcast_ref::<ui::MessageAlbum>() {
        album.unbind();
    }
}

fn find_message_bubble(widget: &gtk::Widget) -> Option<ui::MessageBubble> {
    if let Some(bubble) = widget.downcast_ref::<ui::MessageBubble>() {
        return Some(bubble.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find_message_bubble(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn can_send_messages_in_chat(chat: &model::Chat) -> bool {
    use tdlib::enums::ChatMemberStatus::*;
    let member_status = match chat.chat_type() {
        model::ChatType::Supergroup(supergroup) => Some(supergroup.status()),
        model::ChatType::BasicGroup(supergroup) => Some(supergroup.status()),
        _ => None,
    };
    member_status
        .map(|s| match s.0 {
            Creator(_) => true,
            Administrator(_) => true,
            Member(_) => chat.permissions().0.can_send_basic_messages,
            Restricted(data) => {
                chat.permissions().0.can_send_basic_messages
                    && data.permissions.can_send_basic_messages
            }
            Left => false,
            Banned(_) => false,
        })
        .unwrap_or(true)
}
