use std::cell::OnceCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/indicators.ui")]
    pub(crate) struct MessageIndicators {
        pub(super) message: glib::WeakRef<glib::Object>,
        pub(super) message_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) interaction_info_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        #[template_child]
        pub(super) reply_count_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) reply_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) deleted_icon: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) message_info_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) sending_state_icon: TemplateChild<gtk::Image>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageIndicators {
        const NAME: &'static str = "PaplMessageIndicators";
        type Type = super::MessageIndicators;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("messageindicators");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageIndicators {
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

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.create_signal_groups();
            crate::application::subscribe_time_format_changed(&*obj, |indicators| {
                indicators.update_message_info();
                indicators.notify_parent_label();
            });
        }

        fn dispose(&self) {
            self.obj().unbind();
            let mut child = self.obj().first_child();
            while let Some(child_) = child {
                child = child_.next_sibling();
                child_.unparent();
            }
        }
    }

    impl WidgetImpl for MessageIndicators {}

    #[gtk::template_callbacks]
    impl MessageIndicators {
        #[template_callback]
        fn on_info_released(
            &self,
            n_press: i32,
            _x: f64,
            _y: f64,
            gesture: &gtk::GestureClick,
        ) {
            if n_press != 1 {
                return;
            }
            let obj = self.obj();
            if obj
                .message()
                .and_downcast::<model::Message>()
                .is_some_and(|m| m.is_edited())
            {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let _ = obj.activate_action("message-row.edit-history", None);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageIndicators(ObjectSubclass<imp::MessageIndicators>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageIndicators {
    fn create_signal_groups(&self) {
        let imp = self.imp();

        let message_signal_group = glib::SignalGroup::new::<model::Message>();
        message_signal_group.connect_notify_local(
            Some("is-edited"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_message_info();
                    obj.notify_parent_label();
                }
            ),
        );
        message_signal_group.connect_notify_local(
            Some("deleted-at"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_deleted();
                    obj.notify_parent_label();
                }
            ),
        );
        imp.message_signal_group.set(message_signal_group).unwrap();

        let interaction_info_signal_group =
            glib::SignalGroup::new::<model::MessageInteractionInfo>();
        interaction_info_signal_group.connect_notify_local(
            Some("reply-count"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_reply_count();
                    obj.notify_parent_label();
                }
            ),
        );
        imp.interaction_info_signal_group
            .set(interaction_info_signal_group)
            .unwrap();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("last-read-outbox-message-id"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_sending_state();
                    obj.notify_parent_label();
                }
            ),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();
    }

    pub(crate) fn message(&self) -> Option<glib::Object> {
        self.imp().message.upgrade()
    }

    pub(crate) fn set_message(&self, message: &glib::Object) {
        self.set_message_inner(message, true);
    }

    /// Binds this indicators widget without eagerly triggering `MessageLabel`'s
    /// indicator resize when `MessageBubble::set_label` will update the label immediately after.
    pub(crate) fn set_message_for_bubble(&self, message: &glib::Object) {
        self.set_message_inner(message, false);
    }

    fn set_message_inner(&self, message: &glib::Object, notify_parent: bool) {
        if self.message().as_ref() == Some(message) {
            return;
        }

        let imp = self.imp();

        imp.message.set(Some(message));

        let message = message.downcast_ref::<model::Message>();

        if let Some(group) = imp.message_signal_group.get() {
            group.set_target(message);
        }
        if let Some(group) = imp.interaction_info_signal_group.get() {
            group.set_target(message.map(|message| message.interaction_info()).as_ref());
        }
        // Only outgoing messages need `last-read-outbox-message-id` updates; skip attaching
        // a per-row Chat SignalGroup for incoming and channel messages (90%+ of rows in feeds).
        if let Some(group) = imp.chat_signal_group.get() {
            let target_chat = message
                .filter(|m| m.is_outgoing())
                .map(|m| m.chat_());
            group.set_target(target_chat.as_ref());
        }

        self.update_reply_count();
        self.update_deleted();
        self.update_sending_state();
        self.update_message_info();
        if notify_parent {
            self.notify_parent_label();
        }
    }

    /// Cache key describing the visual layout shape of these indicators so
    /// `MessageLabel` can reuse measured `(width, height)` in O(1) during scroll.
    pub(crate) fn size_cache_key(&self) -> (String, bool, bool, usize) {
        let imp = self.imp();
        let reply_digits = if imp.reply_count_box.is_visible() {
            imp.reply_count_label.label().len()
        } else {
            0
        };
        (
            imp.message_info_label.label().to_string(),
            imp.sending_state_icon.is_visible(),
            imp.deleted_icon.is_visible(),
            reply_digits,
        )
    }

    /// Detaches signal groups and clears `WeakRef`s when pooled or disposed.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let Some(group) = imp.message_signal_group.get() {
            group.set_target(None::<&glib::Object>);
        }
        if let Some(group) = imp.interaction_info_signal_group.get() {
            group.set_target(None::<&glib::Object>);
        }
        if let Some(group) = imp.chat_signal_group.get() {
            group.set_target(None::<&glib::Object>);
        }
        imp.message.set(None);
    }

    fn notify_parent_label(&self) {
        if let Some(parent_label) = self.parent().and_downcast::<crate::ui::MessageLabel>() {
            parent_label.refresh_indicators_size();
        }
    }

    fn update_reply_count(&self) {
        let imp = self.imp();

        let message = self.message().and_downcast::<model::Message>();

        let is_channel_message = message.as_ref()
            .filter(|message| {
                matches!(message.chat_().chat_type(), model::ChatType::Supergroup(data) if data.is_channel())
            })
            .is_some();

        if is_channel_message {
            if imp.reply_count_box.is_visible() {
                imp.reply_count_label.set_label("");
                imp.reply_count_box.set_visible(false);
            }
        } else {
            let reply_count = message
                .as_ref()
                .map(model::Message::interaction_info)
                .map(|interaction_info| interaction_info.reply_count())
                .unwrap_or(0);

            if reply_count > 0 {
                let text = reply_count.to_string();
                if imp.reply_count_label.label().as_str() != text {
                    imp.reply_count_label.set_label(&text);
                }
                if !imp.reply_count_box.is_visible() {
                    imp.reply_count_box.set_visible(true);
                }
            } else if imp.reply_count_box.is_visible() {
                imp.reply_count_label.set_label("");
                imp.reply_count_box.set_visible(false);
            }
        }
    }

    fn update_sending_state(&self) {
        let icon_name = self
            .message()
            .and_downcast::<model::Message>()
            .filter(|message| message.is_outgoing())
            .map(|message| match message.sending_state() {
                Some(state) => match state.0 {
                    tdlib::enums::MessageSendingState::Failed(_) => "message-failed-symbolic",
                    tdlib::enums::MessageSendingState::Pending(_) => "message-pending-symbolic",
                },
                None => {
                    let chat = message.chat_();

                    if chat.is_own_chat() || message.id() <= chat.last_read_outbox_message_id() {
                        "message-read-symbolic"
                    } else {
                        "message-unread-left-symbolic"
                    }
                }
            });

        let imp = self.imp();

        if let Some(icon_name) = icon_name {
            if imp.sending_state_icon.icon_name().as_deref() != Some(icon_name) {
                imp.sending_state_icon.set_icon_name(Some(icon_name));
            }
            if !imp.sending_state_icon.is_visible() {
                imp.sending_state_icon.set_visible(true);
            }
        } else if imp.sending_state_icon.is_visible() {
            imp.sending_state_icon.set_icon_name(None);
            imp.sending_state_icon.set_visible(false);
        }
    }

    fn update_deleted(&self) {
        let deleted_at = self
            .message()
            .and_downcast::<model::Message>()
            .map(|message| message.deleted_at())
            .unwrap_or_default();

        let icon = &self.imp().deleted_icon;
        if deleted_at == 0 {
            if icon.is_visible() {
                icon.set_visible(false);
                icon.set_tooltip_text(None);
            }
            return;
        }
        if !icon.is_visible() {
            icon.set_visible(true);
        }
        let tooltip = glib::DateTime::from_unix_utc(deleted_at)
            .ok()
            .and_then(|t| t.to_local().ok())
            .and_then(|t| t.format(&gettext("%x %l:%M %p")).ok())
            .map(|time| {
                crate::utils::freplace(gettext("Deleted on {time}"), &[("time", &time)])
            });
        icon.set_tooltip_text(tooltip.as_deref());
    }

    fn update_message_info(&self) {
        let message = self.message();

        let label = if let Some(message) = message.and_downcast_ref::<model::Message>() {
            let datetime = message.formatted_time();

            if message.is_edited()
                && message.with_content(|c| {
                    !matches!(c, tdlib::enums::MessageContent::MessageLocation(_))
                })
            {
                format!("{} {}", gettext("edited"), datetime)
            } else {
                datetime.to_owned()
            }
        } else if message
            .and_downcast_ref::<model::SponsoredMessage>()
            .is_some()
        {
            gettext("sponsored")
        } else {
            return;
        };

        let info_label = &self.imp().message_info_label;
        if info_label.label().as_str() != label {
            info_label.set_label(&label);
        }
    }
}
