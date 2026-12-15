use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::OnceLock;

use adw::prelude::*;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

use super::inline_keyboard;

const MAX_WIDTH: i32 = 400;
const SENDER_COLOR_CLASSES: &[&str] = &[
    "sender-text-red",
    "sender-text-orange",
    "sender-text-violet",
    "sender-text-green",
    "sender-text-cyan",
    "sender-text-blue",
    "sender-text-pink",
];

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/bubble.ui")]
    pub(crate) struct MessageBubble {
        pub(super) sender_color_class: RefCell<Option<String>>,
        pub(super) reply_widget: RefCell<Option<ui::MessageReply>>,
        pub(super) current_message: glib::WeakRef<model::Message>,
        pub(super) reactions_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) reactions_bar: RefCell<Option<ui::MessageReactionsBar>>,
        /// Lazily created container for the message's inline keyboard
        pub(super) keyboard: RefCell<Option<gtk::Box>>,
        pub(super) keyboard_message: glib::WeakRef<model::Message>,
        pub(super) keyboard_handler: RefCell<Option<glib::SignalHandlerId>>,
        /// Cached `(message_id, reply_markup)` currently rendered in `keyboard`
        pub(super) rendered_keyboard: RefCell<Option<(i64, Option<tdlib::enums::ReplyMarkup>)>>,
        #[template_child]
        pub(super) box_: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) message_reply_bin: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) prefix_bin: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) message_label: TemplateChild<ui::MessageLabel>,
        #[template_child]
        pub(super) indicators: TemplateChild<ui::MessageIndicators>,
        #[template_child]
        pub(super) suffix_bin: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageBubble {
        const NAME: &'static str = "PaplMessageBubble";
        type Type = super::MessageBubble;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagebubble");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageBubble {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gtk::Widget>("prefix")
                        .write_only()
                        .build(),
                    glib::ParamSpecString::builder("label").write_only().build(),
                    glib::ParamSpecObject::builder::<gtk::Widget>("suffix")
                        .write_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "prefix" => obj.set_prefix(value.get().unwrap()),
                "label" => obj.set_label(value.get().unwrap()),
                "suffix" => obj.set_suffix(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.obj().unbind();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageBubble {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            // Limit the widget width
            if orientation == gtk::Orientation::Horizontal {
                let (minimum, natural, minimum_baseline, natural_baseline) =
                    self.box_.measure(orientation, for_size);

                (
                    minimum.min(MAX_WIDTH),
                    natural.min(MAX_WIDTH),
                    minimum_baseline,
                    natural_baseline,
                )
            } else {
                let adjusted_for_size = for_size.min(MAX_WIDTH);
                self.box_.measure(orientation, adjusted_for_size)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.box_.allocate(width, height, baseline, None);
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageBubble(ObjectSubclass<imp::MessageBubble>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBubble {
    pub(crate) fn update_from_message(&self, message: &model::Message, force_hide_sender: bool) {
        let imp = self.imp();

        imp.indicators.set_message_for_bubble(message.upcast_ref());

        let is_channel = if let model::ChatType::Supergroup(data) = message.chat_().chat_type() {
            data.is_channel()
        } else {
            false
        };

        let outgoing = message.is_outgoing() && !is_channel;
        if outgoing {
            if !self.has_css_class("outgoing") {
                self.add_css_class("outgoing");
            }
        } else if self.has_css_class("outgoing") {
            self.remove_css_class("outgoing");
        }

        let show_sender: Option<(Option<i64>, String)> = if force_hide_sender {
            None
        } else if message.chat_().is_own_chat() {
            if message.is_outgoing() {
                None
            } else {
                message.forward_info().map(|info| {
                    let name = match info.origin() {
                        model::MessageForwardOrigin::User(u) => strings::user_display_name(&u, true),
                        model::MessageForwardOrigin::Chat { chat, .. }
                        | model::MessageForwardOrigin::Channel { chat, .. } => {
                            chat.title().to_string()
                        }
                        model::MessageForwardOrigin::HiddenUser { sender_name }
                        | model::MessageForwardOrigin::MessageImport { sender_name } => {
                            sender_name.clone()
                        }
                    };
                    (info.origin().id(), name)
                })
            }
        } else if message.is_outgoing() {
            if matches!(message.sender(), model::MessageSender::Chat(_)) {
                Some((
                    Some(message.sender().id()),
                    strings::message_sender(&message.sender(), true),
                ))
            } else {
                None
            }
        } else if matches!(
            message.chat_().chat_type(),
            model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
        ) {
            Some((
                Some(message.sender().id()),
                strings::message_sender(&message.sender(), true),
            ))
        } else {
            None
        };

        // Handle reusable MessageReply (supports both Message and Story replies)
        if message.reply_to().is_some() {
            let reply = {
                let mut cached = imp.reply_widget.borrow_mut();
                if let Some(reply) = cached.clone() {
                    reply
                } else {
                    let reply = ui::MessageReply::new_empty();
                    imp.message_reply_bin.set_child(Some(&reply));
                    *cached = Some(reply.clone());
                    reply
                }
            };
            reply.bind_message(Some(message));
            if !reply.is_visible() {
                reply.set_visible(true);
            }
            if !imp.message_reply_bin.is_visible() {
                imp.message_reply_bin.set_visible(true);
            }

            if !self.has_css_class("with-reply") {
                self.add_css_class("with-reply");
            }
        } else {
            if let Some(reply) = imp.reply_widget.borrow().as_ref() {
                reply.bind_message(None);
                if reply.is_visible() {
                    reply.set_visible(false);
                }
            }
            if imp.message_reply_bin.is_visible() {
                imp.message_reply_bin.set_visible(false);
            }

            if self.has_css_class("with-reply") {
                self.remove_css_class("with-reply");
            }
        }

        // Show sender label directly without allocating an ExpressionWatch per row
        if let Some((maybe_id, sender_name)) = show_sender {
            if imp.sender_label.label().as_str() != sender_name {
                imp.sender_label.set_label(&sender_name);
            }
            self.update_sender_color(maybe_id);
            if !imp.sender_label.is_visible() {
                imp.sender_label.set_visible(true);
            }
            if !self.has_css_class("with-sender") {
                self.add_css_class("with-sender");
            }
        } else {
            if let Some(old_class) = imp.sender_color_class.take() {
                imp.sender_label.remove_css_class(&old_class);
            }
            if imp.sender_label.is_visible() {
                imp.sender_label.set_label("");
                imp.sender_label.set_visible(false);
            }
            if self.has_css_class("with-sender") {
                self.remove_css_class("with-sender");
            }
        }

        // Lazy reactions bar: do NOT allocate FlowBox/widgets on messages with 0 reactions.
        if let (Some(old_msg), Some(hid)) = (
            imp.current_message.upgrade(),
            imp.reactions_handler.take(),
        ) {
            old_msg.interaction_info().disconnect(hid);
        }
        imp.current_message.set(Some(message));

        if message.interaction_info().has_reactions() {
            let bar = self.ensure_reactions_bar();
            bar.set_message(Some(message));
        } else {
            if let Some(bar) = imp.reactions_bar.borrow().clone() {
                bar.set_message(None);
            }
            let hid = message.interaction_info().connect_reactions_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                message,
                move |_| {
                    if obj.imp().current_message.upgrade().as_ref() == Some(&message)
                        && message.interaction_info().has_reactions()
                    {
                        let bar = obj.ensure_reactions_bar();
                        bar.set_message(Some(&message));
                    }
                }
            ));
            imp.reactions_handler.replace(Some(hid));
        }

        self.update_inline_keyboard(Some(message));
    }

    /// Binds (or, with `None`, unbinds) the inline keyboard to `message`, making sure
    /// no signal handler is leaked across ListView recycling.
    fn update_inline_keyboard(&self, message: Option<&model::Message>) {
        let imp = self.imp();

        if let (Some(old), Some(hid)) = (imp.keyboard_message.upgrade(), imp.keyboard_handler.take())
        {
            old.disconnect(hid);
        }
        imp.keyboard_message.set(message);

        let Some(message) = message else {
            // Keep rendered buttons cached across unbind so rebinding the same message is a no-op.
            if let Some(container) = imp.keyboard.borrow().as_ref() {
                if container.is_visible() {
                    container.set_visible(false);
                }
            }
            if self.has_css_class("with-keyboard") {
                self.remove_css_class("with-keyboard");
            }
            return;
        };

        self.refresh_inline_keyboard(Some(message));

        let hid = message.connect_reply_markup_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| obj.refresh_inline_keyboard(Some(message))
        ));
        imp.keyboard_handler.replace(Some(hid));
    }

    fn refresh_inline_keyboard(&self, message: Option<&model::Message>) {
        let imp = self.imp();

        match message.filter(|m| m.has_inline_keyboard()) {
            Some(message) => {
                let container = {
                    let mut cached = imp.keyboard.borrow_mut();
                    cached
                        .get_or_insert_with(|| {
                            let container = gtk::Box::builder()
                                .orientation(gtk::Orientation::Vertical)
                                .spacing(4)
                                .margin_top(4)
                                .margin_bottom(4)
                                .margin_start(4)
                                .margin_end(4)
                                .build();
                            imp.box_.append(&container);
                            container
                        })
                        .clone()
                };
                let key = (message.id(), message.reply_markup());
                if imp.rendered_keyboard.borrow().as_ref() != Some(&key) {
                    inline_keyboard::populate(&container, message);
                    imp.rendered_keyboard.replace(Some(key));
                }
                if !container.is_visible() {
                    container.set_visible(true);
                }
                if !self.has_css_class("with-keyboard") {
                    self.add_css_class("with-keyboard");
                }
            }
            None => {
                if imp.rendered_keyboard.take().is_some() {
                    if let Some(container) = imp.keyboard.borrow().as_ref() {
                        inline_keyboard::clear(container);
                    }
                }
                if let Some(container) = imp.keyboard.borrow().as_ref() {
                    if container.is_visible() {
                        container.set_visible(false);
                    }
                }
                if self.has_css_class("with-keyboard") {
                    self.remove_css_class("with-keyboard");
                }
            }
        }
    }

    fn ensure_reactions_bar(&self) -> ui::MessageReactionsBar {
        let imp = self.imp();
        let mut cached = imp.reactions_bar.borrow_mut();
        if let Some(bar) = cached.clone() {
            bar
        } else {
            let bar = ui::MessageReactionsBar::new();
            imp.box_.append(&bar);
            // Keep the inline keyboard below the reactions
            if let Some(keyboard) = imp.keyboard.borrow().as_ref() {
                imp.box_.reorder_child_after(keyboard, Some(&bar));
            }
            *cached = Some(bar.clone());
            bar
        }
    }

    pub(crate) fn open_reaction_picker(&self) {
        let Some(message) = self.imp().current_message.upgrade() else {
            return;
        };
        let bar = self.ensure_reactions_bar();
        bar.set_message(Some(&message));
        bar.open_picker();
    }

    pub(crate) fn update_from_sponsored_message(
        &self,
        sponsored_message: &model::SponsoredMessage,
    ) {
        let imp = self.imp();

        imp.indicators.set_message_for_bubble(sponsored_message.upcast_ref());

        if self.has_css_class("outgoing") {
            self.remove_css_class("outgoing");
        }

        if let Some(reply) = imp.reply_widget.borrow().as_ref() {
            reply.bind_message(None);
            if reply.is_visible() {
                reply.set_visible(false);
            }
        }
        if imp.message_reply_bin.is_visible() {
            imp.message_reply_bin.set_visible(false);
        }
        if self.has_css_class("with-reply") {
            self.remove_css_class("with-reply");
        }

        imp.sender_label
            .set_label(&sponsored_message.sponsor_label());

        let label_hash = hash_label(&sponsored_message.sponsor_label());

        self.update_sender_color(Some(label_hash));

        if !imp.sender_label.is_visible() {
            imp.sender_label.set_visible(true);
        }
        if !self.has_css_class("with-sender") {
            self.add_css_class("with-sender");
        }

        if let (Some(old_msg), Some(hid)) = (
            imp.current_message.upgrade(),
            imp.reactions_handler.take(),
        ) {
            old_msg.interaction_info().disconnect(hid);
        }
        imp.current_message.set(None);
        self.update_inline_keyboard(None);

        let bar = imp.reactions_bar.borrow().clone();
        if let Some(bar) = bar {
            bar.set_message(None);
        }
    }

    /// Disconnects per-message signal handlers and clears `WeakRef`s when unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old_msg), Some(hid)) = (
            imp.current_message.upgrade(),
            imp.reactions_handler.take(),
        ) {
            old_msg.interaction_info().disconnect(hid);
        }
        imp.current_message.set(None);
        imp.indicators.unbind();
        self.update_inline_keyboard(None);

        if let Some(reply) = imp.reply_widget.borrow().as_ref() {
            reply.bind_message(None);
        }
        if let Some(bar) = imp.reactions_bar.borrow().as_ref() {
            bar.set_message(None);
        }
    }

    pub(crate) fn set_prefix(&self, prefix: Option<&gtk::Widget>) {
        self.imp().prefix_bin.set_child(prefix);
    }

    pub(crate) fn set_label(&self, label: String) {
        let imp = self.imp();
        let is_empty = label.is_empty();

        if is_empty {
            imp.message_label.set_label(String::new());
            if imp.message_label.is_visible() {
                imp.message_label.set_visible(false);
            }

            if self.has_css_class("with-label") {
                self.remove_css_class("with-label");
            }
        } else {
            imp.message_label.set_label(label);
            if !imp.message_label.is_visible() {
                imp.message_label.set_visible(true);
            }

            if !self.has_css_class("with-label") {
                self.add_css_class("with-label");
            }
        }

        self.update_indicators_position(is_empty);
        if !is_empty {
            imp.message_label.refresh_indicators_size();
        }
    }

    pub(crate) fn add_message_label_class(&self, class: &str) {
        self.imp().message_label.add_label_class(class);
    }

    pub(crate) fn set_suffix(&self, prefix: Option<&gtk::Widget>) {
        self.imp().suffix_bin.set_child(prefix);
    }

    fn update_sender_color(&self, sender_id: Option<i64>) {
        let imp = self.imp();

        let color_class = SENDER_COLOR_CLASSES[sender_id
            .map(|id| id as usize)
            .unwrap_or_else(|| hash_label(&imp.sender_label.label()) as usize)
            % SENDER_COLOR_CLASSES.len()];

        if imp.sender_color_class.borrow().as_deref() == Some(color_class) {
            return;
        }

        if let Some(old_class) = imp.sender_color_class.take() {
            imp.sender_label.remove_css_class(&old_class);
        }

        imp.sender_label.add_css_class(color_class);
        imp.sender_color_class.replace(Some(color_class.into()));
    }

    fn update_indicators_position(&self, label_is_empty: bool) {
        let imp = self.imp();

        if label_is_empty && imp.message_label.indicators().is_some() {
            imp.message_label.set_indicators(None);
            imp.overlay.add_overlay(&*imp.indicators);
        } else if !label_is_empty && imp.message_label.indicators().is_none() {
            imp.overlay.remove_overlay(&*imp.indicators);
            imp.message_label
                .set_indicators(Some(imp.indicators.clone()));
        }
    }
}

fn hash_label(label: &str) -> i64 {
    let mut hasher = DefaultHasher::new();
    label.hash(&mut hasher);
    hasher.finish() as i64
}
