use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct PinnedMessageBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) pinned_message_id: Cell<Option<i64>>,
        pub(super) load_generation: Cell<u64>,
        pub(super) permissions_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) title_label: gtk::Label,
        pub(super) preview_label: gtk::Label,
        pub(super) unpin_button: gtk::Button,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PinnedMessageBar {
        const NAME: &'static str = "PaplPinnedMessageBar";
        type Type = super::PinnedMessageBar;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for PinnedMessageBar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("jump-to-message")
                    .param_types([i64::static_type()])
                    .build()]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.set_chat(value.get::<Option<model::Chat>>().unwrap().as_ref()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build_ui();
        }

        fn dispose(&self) {
            if let (Some(chat), Some(handler)) =
                (self.chat.upgrade(), self.permissions_handler.take())
            {
                chat.disconnect(handler);
            }
        }
    }

    impl WidgetImpl for PinnedMessageBar {}
    impl BinImpl for PinnedMessageBar {}
}

glib::wrapper! {
    pub(crate) struct PinnedMessageBar(ObjectSubclass<imp::PinnedMessageBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for PinnedMessageBar {
    fn default() -> Self {
        Self::new()
    }
}

impl PinnedMessageBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        self.set_visible(false);

        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(4)
            .margin_bottom(4)
            .build();

        let jump_button = gtk::Button::builder()
            .hexpand(true)
            .css_classes(["flat"])
            .build();

        let content_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .build();

        let icon = gtk::Image::builder()
            .icon_name("view-pin-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["accent"])
            .build();

        let text_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(1)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();

        imp.title_label.set_xalign(0.0);
        imp.title_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.title_label.set_single_line_mode(true);
        imp.title_label.add_css_class("caption-heading");
        imp.title_label.add_css_class("accent");

        imp.preview_label.set_xalign(0.0);
        imp.preview_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.preview_label.set_single_line_mode(true);
        imp.preview_label.add_css_class("caption");
        imp.preview_label.add_css_class("dim-label");

        text_box.append(&imp.title_label);
        text_box.append(&imp.preview_label);

        content_box.append(&icon);
        content_box.append(&text_box);
        jump_button.set_child(Some(&content_box));

        jump_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if let Some(message_id) = obj.imp().pinned_message_id.get() {
                    obj.emit_by_name::<()>("jump-to-message", &[&message_id]);
                }
            }
        ));

        imp.unpin_button.set_icon_name("window-close-symbolic");
        imp.unpin_button.set_valign(gtk::Align::Center);
        imp.unpin_button
            .set_tooltip_text(Some(&gettext("Unpin message")));
        imp.unpin_button.add_css_class("flat");
        imp.unpin_button.add_css_class("circular");
        imp.unpin_button.set_visible(false);

        imp.unpin_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.unpin_current_message();
            }
        ));

        row.append(&jump_button);
        row.append(&imp.unpin_button);

        outer.append(&row);
        outer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        self.set_child(Some(&outer));
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        let old_chat = self.chat();
        if old_chat.as_ref() == chat {
            return;
        }

        let imp = self.imp();
        if let (Some(old_chat), Some(handler)) = (old_chat, imp.permissions_handler.take()) {
            old_chat.disconnect(handler);
        }

        imp.chat.set(chat);
        imp.topic_id.replace(None);
        imp.pinned_message_id.set(None);
        self.set_visible(false);

        if let Some(chat) = chat {
            let handler = chat.connect_permissions_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |chat| {
                    obj.imp().unpin_button.set_visible(can_unpin_chat(chat));
                }
            ));
            imp.permissions_handler.replace(Some(handler));
            imp.unpin_button.set_visible(can_unpin_chat(chat));
            self.refresh();
        } else {
            imp.load_generation
                .set(imp.load_generation.get().wrapping_add(1));
        }

        self.notify("chat");
    }

    #[allow(dead_code)]
    pub(crate) fn pinned_message_id(&self) -> Option<i64> {
        self.imp().pinned_message_id.get()
    }

    pub(crate) fn set_topic_id(&self, topic_id: Option<tdlib::enums::MessageTopic>) {
        if *self.imp().topic_id.borrow() == topic_id {
            return;
        }
        self.imp().topic_id.replace(topic_id);
        self.refresh();
    }

    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        let gen = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(gen);

        let Some(chat) = self.chat() else {
            imp.pinned_message_id.set(None);
            self.set_visible(false);
            return;
        };

        let chat_id = chat.id();
        let topic_id = imp.topic_id.borrow().clone();
        let client_id = chat.session_().client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let result = tdlib::functions::search_chat_messages(
                    chat_id,
                    topic_id,
                    String::new(),
                    None,
                    0,
                    0,
                    1,
                    Some(tdlib::enums::SearchMessagesFilter::Pinned),
                    client_id,
                )
                .await;

                let imp = obj.imp();
                if imp.load_generation.get() != gen {
                    return;
                }

                match result {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => {
                        if let Some(td_msg) = found.messages.into_iter().next() {
                            let message = model::Message::new(&chat, td_msg);
                            let msg_id = message.id();
                            let sender = strings::message_sender(&message.sender(), true);
                            let preview =
                                strings::message_content(&message).replace(['\n', '\r'], " ");

                            imp.pinned_message_id.set(Some(msg_id));
                            imp.title_label.set_text(&gettext_f(
                                "Pinned · {sender}",
                                &[("sender", &sender)],
                            ));
                            imp.preview_label.set_text(&preview);
                            imp.unpin_button.set_visible(can_unpin_chat(&chat));
                            obj.set_visible(true);
                        } else {
                            imp.pinned_message_id.set(None);
                            obj.set_visible(false);
                        }
                    }
                    Err(e) => {
                        log::debug!("Failed to fetch pinned message for chat {chat_id}: {e:?}");
                        imp.pinned_message_id.set(None);
                        obj.set_visible(false);
                    }
                }
            }
        ));
    }

    fn unpin_current_message(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Some(message_id) = self.imp().pinned_message_id.get() else {
            return;
        };
        if !can_unpin_chat(&chat) {
            return;
        }

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        self.imp().unpin_button.set_sensitive(false);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let res = tdlib::functions::unpin_chat_message(chat_id, message_id, client_id).await;
                obj.imp().unpin_button.set_sensitive(true);
                match res {
                    Ok(_) => obj.refresh(),
                    Err(e) => {
                        log::warn!("Failed to unpin message {message_id}: {e:?}");
                    }
                }
            }
        ));
    }

    pub(crate) fn connect_jump_to_message<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("jump-to-message", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let message_id = values[1].get::<i64>().unwrap();
            f(&obj, message_id);
            None
        })
    }
}

fn can_unpin_chat(chat: &model::Chat) -> bool {
    use tdlib::enums::ChatMemberStatus::*;

    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => true,
        model::ChatType::BasicGroup(group) => match group.status().0 {
            Creator(_) => true,
            Administrator(admin) => admin.rights.can_pin_messages,
            Member(_) => chat.permissions().0.can_pin_messages,
            Restricted(r) => r.permissions.can_pin_messages && chat.permissions().0.can_pin_messages,
            Left | Banned(_) => false,
        },
        model::ChatType::Supergroup(sg) => match sg.status().0 {
            Creator(_) => true,
            Administrator(admin) => {
                if sg.is_channel() {
                    admin.rights.can_edit_messages
                } else {
                    admin.rights.can_pin_messages
                }
            }
            Member(_) => !sg.is_channel() && chat.permissions().0.can_pin_messages,
            Restricted(r) => {
                !sg.is_channel()
                    && r.permissions.can_pin_messages
                    && chat.permissions().0.can_pin_messages
            }
            Left | Banned(_) => false,
        },
    }
}
