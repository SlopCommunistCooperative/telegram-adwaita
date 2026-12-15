use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;
use crate::ui::MessageBaseExt;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/text.ui")]
    pub(crate) struct MessageText {
        pub(super) content_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<glib::Object>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageText {
        const NAME: &'static str = "PaplMessageText";
        type Type = super::MessageText;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageText {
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
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let (Some(old), Some(handler_id)) =
                (self.message.upgrade(), self.content_handler.take())
            {
                old.disconnect(handler_id);
            }
        }
    }

    impl WidgetImpl for MessageText {}
    impl ui::MessageBaseImpl for MessageText {}
}

glib::wrapper! {
    pub(crate) struct MessageText(ObjectSubclass<imp::MessageText>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageText {
    type Message = glib::Object;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let (Some(old), Some(handler_id)) = (old_message, imp.content_handler.take()) {
            old.disconnect(handler_id);
        }

        if let Some(message) = message.downcast_ref::<model::Message>() {
            imp.message_bubble.update_from_message(message, false);
            imp.message_bubble.set_label(message.formatted_markup());

            let handler_id = message.connect_content_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |message| {
                    obj.imp().message_bubble.set_label(message.formatted_markup());
                }
            ));
            imp.content_handler.replace(Some(handler_id));
        } else if let Some(sponsored_message) = message.downcast_ref::<model::SponsoredMessage>() {
            imp.message_bubble
                .update_from_sponsored_message(sponsored_message);
            imp.message_bubble
                .set_label(format_sponsored_content_text(sponsored_message.content().0));
        } else {
            unreachable!("Unexpected message type: {:?}", message);
        }

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessageText {
    /// Disconnects signal handlers and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        if let (Some(old), Some(handler_id)) =
            (imp.message.upgrade(), imp.content_handler.take())
        {
            old.disconnect(handler_id);
        }
        imp.message.set(None);
        imp.message_bubble.unbind();
    }
}

fn format_sponsored_content_text(content: tdlib::enums::MessageContent) -> String {
    match content {
        tdlib::enums::MessageContent::MessageText(content) => {
            utils::parse_formatted_text(content.text)
        }
        _ => format!("<i>{}</i>", gettext("This message is unsupported")),
    }
}
