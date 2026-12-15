use std::cell::Cell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::clone;
use glib::ParamSpec;
use glib::Properties;
use glib::Value;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::MessageReply)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/reply.ui")]
    pub(crate) struct MessageReply {
        pub(super) sender_color_class: RefCell<Option<String>>,
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        pub(super) generation: Cell<u64>,

        #[property(get, set = Self::set_message, explicit_notify, nullable)]
        pub(super) message: glib::WeakRef<model::Message>,

        #[template_child]
        pub(super) separator: TemplateChild<gtk::Separator>,
        #[template_child]
        pub(super) labels_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) message_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageReply {
        const NAME: &'static str = "PaplMessageReply";
        type Type = super::MessageReply;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
            klass.set_css_name("messagereply");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageReply {
        fn properties() -> &'static [ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &Value, pspec: &ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &ParamSpec) -> Value {
            self.derived_property(id, pspec)
        }

        fn dispose(&self) {
            self.clear_bindings();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageReply {}

    impl MessageReply {
        pub(super) fn clear_bindings(&self) {
            let mut bindings = self.bindings.borrow_mut();
            while let Some(binding) = bindings.pop() {
                binding.unwatch();
            }
        }

        pub(super) fn set_message(&self, message: Option<model::Message>) {
            let obj = self.obj();
            if self.message.upgrade() == message {
                return;
            }

            self.message.set(message.as_ref());
            obj.reload_reply(message.as_ref());
            obj.notify_message();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageReply(ObjectSubclass<imp::MessageReply>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MessageReply {
    fn default() -> Self {
        Self::new_empty()
    }
}

impl MessageReply {
    pub(crate) fn new_empty() -> Self {
        glib::Object::new()
    }

    pub(crate) fn bind_message(&self, message: Option<&model::Message>) {
        self.set_message(message);
    }

    pub(crate) fn set_max_char_width(&self, n_chars: i32) {
        self.imp().message_label.set_max_width_chars(n_chars);
        self.imp().sender_label.set_max_width_chars(n_chars);
    }

    fn reset_visuals(&self) {
        let imp = self.imp();
        imp.clear_bindings();

        if let Some(class) = imp.sender_color_class.take() {
            self.remove_css_class(&class);
        }

        imp.sender_label.set_label("");
        imp.sender_label.set_visible(false);
        imp.message_label.set_label("");
    }

    fn reload_reply(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        let gen = imp.generation.get().wrapping_add(1);
        imp.generation.set(gen);

        self.reset_visuals();

        let Some(message) = message else {
            return;
        };
        let Some(reply_to) = message.reply_to() else {
            return;
        };

        let is_outgoing = message.is_outgoing();

        match reply_to.0 {
            tdlib::enums::MessageReplyTo::Message(reply_to) => {
                let Some(own_chat) = message.chat() else {
                    return;
                };
                let target_chat = if reply_to.chat_id != 0 && reply_to.chat_id != own_chat.id() {
                    own_chat.session_().try_chat(reply_to.chat_id)
                } else {
                    Some(own_chat)
                };

                let Some(chat) = target_chat else {
                    imp.message_label.set_label(&gettext("Deleted message"));
                    return;
                };

                // Fast path: message is already cached in memory
                if let Some(replied_message) = chat.message(reply_to.message_id) {
                    self.update_from_message(&replied_message, is_outgoing);
                    return;
                }

                imp.message_label.set_label(&gettext("Loading…"));
                let message_id = reply_to.message_id;
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    chat,
                    async move {
                        let result = chat.fetch_message(message_id).await;
                        if obj.imp().generation.get() != gen {
                            return;
                        }
                        match result {
                            Ok(replied_message) => {
                                obj.update_from_message(&replied_message, is_outgoing);
                            }
                            Err(_) => {
                                obj.imp()
                                    .message_label
                                    .set_label(&gettext("Deleted message"));
                            }
                        }
                    }
                ));
            }
            tdlib::enums::MessageReplyTo::Story(story) => {
                if let Some(poster_chat) = message
                    .chat()
                    .and_then(|c| c.session_().try_chat(story.story_poster_chat_id))
                {
                    imp.sender_label.set_label(&poster_chat.title());
                    imp.sender_label.set_visible(true);
                }
                imp.message_label.set_label(&gettext("Story"));
            }
        }
    }

    fn update_from_message(&self, replied_message: &model::Message, is_outgoing: bool) {
        let imp = self.imp();
        imp.clear_bindings();

        // Remove the previous color css class
        let mut sender_color_class = imp.sender_color_class.borrow_mut();
        if let Some(class) = sender_color_class.take() {
            self.remove_css_class(&class);
        }

        // Show sender label, if needed
        let show_sender = replied_message
            .chat()
            .map(|chat| {
                !matches!(
                    chat.chat_type(),
                    model::ChatType::Supergroup(data) if data.is_channel()
                )
            })
            .unwrap_or(false);
        if show_sender {
            let sender_name_expression = replied_message.sender_name_expression();
            let sender_binding =
                sender_name_expression.bind(&*imp.sender_label, "label", glib::Object::NONE);

            imp.bindings.borrow_mut().push(sender_binding);

            if !is_outgoing {
                // Color sender label
                if let model::MessageSender::User(user) = replied_message.sender() {
                    let classes = &[
                        "sender-text-red",
                        "sender-text-orange",
                        "sender-text-violet",
                        "sender-text-green",
                        "sender-text-cyan",
                        "sender-text-blue",
                        "sender-text-pink",
                    ];

                    let color_class = classes[user.id() as usize % classes.len()];
                    self.add_css_class(color_class);

                    *sender_color_class = Some(color_class.into());
                }
            }
            imp.sender_label.set_visible(true);
        } else {
            imp.sender_label.set_label("");
            imp.sender_label.set_visible(false);
        }

        let caption = strings::message_content(replied_message);
        imp.message_label.set_label(&caption);
    }
}
