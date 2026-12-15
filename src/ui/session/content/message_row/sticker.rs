use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;
use crate::ui::MessageBaseExt;

const MAX_REPLY_CHAR_WIDTH: i32 = 18;

const STICKER_SIZE: i32 = 176;
const EMOJI_SIZE: i32 = 112;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/mrcook1e/TelegramAdwaita/ui/session/content/message_row/sticker.ui")]
    pub(crate) struct MessageSticker {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) reply_widget: RefCell<Option<ui::MessageReply>>,
        pub(super) reply_before_overlay: Cell<bool>,
        #[template_child]
        pub(super) main_row: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) click: TemplateChild<gtk::GestureClick>,
        #[template_child]
        pub(super) sticker: TemplateChild<ui::Sticker>,
        #[template_child]
        pub(super) indicators: TemplateChild<ui::MessageIndicators>,
        #[template_child]
        pub(super) reactions_bar: TemplateChild<ui::MessageReactionsBar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageSticker {
        const NAME: &'static str = "PaplMessageSticker";
        type Type = super::MessageSticker;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("messagesticker");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageSticker {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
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
            self.obj().unbind();
        }
    }

    impl WidgetImpl for MessageSticker {}
    impl ui::MessageBaseImpl for MessageSticker {}

    #[gtk::template_callbacks]
    impl MessageSticker {
        #[template_callback]
        fn on_pressed(&self, _n_press: i32, _x: f64, _y: f64) {
            self.sticker.play_animation();
            if self.sticker.set_id() != 0 {
                self.sticker.open_sticker_set();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageSticker(ObjectSubclass<imp::MessageSticker>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageSticker {
    pub(crate) fn pause_media(&self) {
        self.imp().sticker.pause_animation();
    }

    /// Pauses animation and clears `WeakRef`s when pooled/unbound.
    pub(crate) fn unbind(&self) {
        self.pause_media();
        let imp = self.imp();
        imp.message.set(None);
        imp.indicators.unbind();
        imp.reactions_bar.set_message(None);
        if let Some(reply) = imp.reply_widget.borrow().as_ref() {
            reply.bind_message(None);
        }
    }

    pub(crate) fn open_reaction_picker(&self) {
        self.imp().reactions_bar.open_picker();
    }
}

impl ui::MessageBaseExt for MessageSticker {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.message.set(Some(message));

        imp.indicators.set_message(message.upcast_ref());
        let is_outgoing = message.is_outgoing();
        let align = if is_outgoing {
            gtk::Align::End
        } else {
            gtk::Align::Start
        };
        imp.main_row.set_halign(align);
        imp.reactions_bar.set_halign(align);
        imp.reactions_bar.set_message(Some(message));

        if message.reply_to().is_some() {
            let reply = {
                let mut cached = imp.reply_widget.borrow_mut();
                if let Some(reply) = cached.clone() {
                    if imp.reply_before_overlay.get() != is_outgoing {
                        if is_outgoing {
                            imp.main_row.reorder_child_after(&imp.overlay.get(), Some(&reply));
                        } else {
                            imp.main_row.reorder_child_after(&reply, Some(&imp.overlay.get()));
                        }
                        imp.reply_before_overlay.set(is_outgoing);
                    }
                    reply
                } else {
                    let reply = ui::MessageReply::new_empty();
                    reply.set_valign(gtk::Align::Start);
                    reply.set_max_char_width(MAX_REPLY_CHAR_WIDTH);
                    if is_outgoing {
                        imp.main_row.prepend(&reply);
                    } else {
                        imp.main_row.append(&reply);
                    }
                    imp.reply_before_overlay.set(is_outgoing);
                    *cached = Some(reply.clone());
                    reply
                }
            };
            reply.bind_message(Some(message));
            reply.set_visible(true);
        } else if let Some(reply) = imp.reply_widget.borrow().as_ref() {
            reply.bind_message(None);
            reply.set_visible(false);
        }

        let (sticker, looped, is_emoji) = match message.content().0 {
            tdlib::enums::MessageContent::MessageSticker(data) => (data.sticker, true, false),
            tdlib::enums::MessageContent::MessageAnimatedEmoji(data) => {
                let Some(sticker) = data.animated_emoji.sticker else {
                    return;
                };
                let looped = matches!(
                    sticker.full_type,
                    tdlib::enums::StickerFullType::CustomEmoji(_)
                );
                (sticker, looped, true)
            }
            _ => return,
        };

        match &sticker.full_type {
            tdlib::enums::StickerFullType::CustomEmoji(data) if data.needs_repainting => {
                self.add_css_class("needs-repainting")
            }
            _ => self.remove_css_class("needs-repainting"),
        }

        let (size, margin_bottom) = if is_emoji {
            (EMOJI_SIZE, 8)
        } else {
            (STICKER_SIZE, 0)
        };

        imp.sticker.set_longer_side_size(size);
        imp.sticker.set_margin_bottom(margin_bottom);

        imp.sticker
            .update_sticker(sticker, looped, message.chat_().session_());

        self.notify("message");
    }
}
